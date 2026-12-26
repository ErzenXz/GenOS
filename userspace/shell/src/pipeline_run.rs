//! Resumable bounded native pipelines. The backend owns the syscall boundary.
use crate::pipeline::Plan;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Pending,
    BrokenPeer,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Running,
    Parked,
    Sleeping,
    Done(u8),
}

pub trait Backend {
    fn pair(&mut self) -> Result<(u64, u64), Error>;
    /// Success moves both ends before the child becomes runnable; failure moves neither.
    fn spawn(&mut self, command: &[u8], reader: u64, writer: u64) -> Result<u64, Error>;
    fn close(&mut self, handle: u64) -> bool;
    fn read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error>;
    fn write(&mut self, handle: u64, input: &[u8]) -> Result<usize, Error>;
    fn open(&mut self, path: &[u8], output: bool, append: bool) -> Result<u64, Error>;
    fn file_read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error>;
    /// May sanitize the disposable output staging buffer for console records.
    /// File output must preserve its bytes; partial retries keep the same buffer.
    /// The backend may sanitize console scratch in place. File output must
    /// preserve its bytes; a partial acknowledgement retries the remaining slice.
    fn output(&mut self, file: u64, bytes: &mut [u8]) -> Result<usize, Error>;
    fn state(&mut self, child: u64) -> Result<State, Error>;
    fn reap(&mut self, child: u64) -> Result<u8, Error>;
    fn kill(&mut self, child: u64);
    fn cancel(&mut self, child: u64) -> bool;
    /// A terminal but still owned child needs no delegation.
    fn delegate(&mut self, child: u64) -> bool;
    /// Return true for an already terminal record, false on lost authority.
    fn suspend(&mut self, child: u64, paused: bool) -> bool;
    /// Nonblocking control check, independent of child state or buffered output.
    fn poll_interrupt(&mut self) -> Result<bool, Error> {
        Ok(false)
    }
    /// Called only for the explicit hold worker after upstream children park.
    fn interrupt(&mut self) -> bool;
    fn peer_parked(&mut self) {}
    fn pause(&mut self);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub status: u8,
    pub stages: [Option<u8>; 3],
    /// One-based position, bounded by the three native child handles.
    pub failed_stage: Option<u8>,
    /// At most one canceled wait per native child (three total).
    pub canceled_waits: Option<u8>,
}

impl Report {
    const INITIAL: Self = Self {
        status: 125,
        stages: [None; 3],
        failed_stage: None,
        canceled_waits: None,
    };
}

#[derive(Clone, Copy)]
enum Observation {
    None,
    Hold,
    Death,
}

/// Owns native child/file/stream handles across bounded pump turns.
///
/// Each job borrows its backend adapter until drop. Multiple adapters may use
/// the same authenticated supervisor, subject to existing resource budgets.
/// Stepping never calls `Backend::pause`; the caller yields between turns.
/// Backend operations may wait for kernel completion. This state confers no
/// foreground input/mode authority; that requires process-manager delegation.
// Keep frequently accessed cursors near the handle fields on the fixed-size
// native shell; this layout is private and does not define a userspace ABI.
#[repr(C)]
pub struct Job<'a, B: Backend> {
    backend: &'a mut B,
    ends: [u64; 4],
    children: [u64; 3],
    files: [u64; 2],
    feed: u64,
    drain: u64,
    report: Report,
    turns: u16,
    pending: u8,
    offset: u8,
    output_length: u8,
    written: u8,
    // Zero marks a finished job; admission validates the full usize count first.
    count: u8,
    observation: Observation,
    input: [u8; 128],
    output: [u8; 80],
}

impl<'a, B: Backend> Job<'a, B> {
    /// Admit at most three stages without retaining the command-line storage.
    /// Admission failure returns a finished, cleaned-up job with its report.
    // Keep admission separate from pumping within the fixed native RX budget.
    #[inline(never)]
    pub fn start(plan: &Plan<'_>, backend: &'a mut B) -> Self {
        let mut job = Self::idle(backend);
        job.launch(plan);
        job
    }

    fn idle(backend: &'a mut B) -> Self {
        Self {
            backend,
            ends: [0; 4],
            children: [0; 3],
            files: [0; 2],
            report: Report::INITIAL,
            feed: 0,
            drain: 0,
            input: [0; 128],
            pending: 0,
            offset: 0,
            output: [0; 80],
            output_length: 0,
            written: 0,
            count: 0,
            turns: 0,
            observation: Observation::None,
        }
    }

    fn launch(&mut self, plan: &Plan<'_>) {
        self.count = plan.count as u8;
        self.turns = 4096;
        self.pending = 0;
        self.offset = 0;
        self.output_length = 0;
        self.written = 0;
        self.feed = 0;
        self.drain = 0;
        self.report = Report::INITIAL;
        if let Err(status) = self.admit(plan) {
            self.finish(status);
        }
    }

    fn finish(&mut self, status: u8) -> Report {
        self.report.status = status;
        if !self.cleanup() {
            self.report.status = 2;
        }
        self.count = 0;
        self.report
    }

    /// Called once after arming. A partial handoff must retire all stages
    /// before the caller disarms and returns to the prompt.
    pub fn foreground(&mut self) {
        if self.count != 0
            && self
                .children
                .iter()
                .any(|&child| child != 0 && !self.backend.delegate(child))
        {
            self.finish(2);
        }
    }

    /// Cancel the whole job without another I/O turn or child scheduling tick.
    /// Finished reports are immutable, including after repeated controls.
    pub fn interrupt(&mut self) -> Report {
        if self.count == 0 {
            return self.report;
        }
        self.cancel_waits();
        self.finish(130)
    }

    fn cancel_waits(&mut self) {
        let mut canceled = 0;
        for child in self.children.iter().copied().filter(|child| *child != 0) {
            canceled += u8::from(self.backend.cancel(child));
        }
        self.report.canceled_waits = Some(canceled);
    }
    fn pair(&mut self) -> Result<(u64, u64), Error> {
        let (reader, writer) = self.backend.pair()?;
        // At most two retained boundary ends plus the next pair, including setup.
        for handle in [reader, writer] {
            let slot = self.ends.iter_mut().find(|end| **end == 0).unwrap();
            *slot = handle;
        }
        Ok((reader, writer))
    }

    fn forget(&mut self, handle: u64) {
        *self.ends.iter_mut().find(|end| **end == handle).unwrap() = 0;
    }

    fn close(&mut self, handle: u64) -> Result<(), Error> {
        if !self.backend.close(handle) {
            return Err(Error::Failed);
        }
        self.forget(handle);
        Ok(())
    }

    fn admit(&mut self, plan: &Plan<'_>) -> Result<(), u8> {
        if plan.count == 0 || plan.count > self.children.len() {
            return Err(125);
        }
        self.observation = if plan.stages[plan.count - 1] == b"hold" {
            Observation::Hold
        } else if plan.count == 3 && matches!(plan.stages[1], b"die" | b"fault") {
            Observation::Death
        } else {
            Observation::None
        };
        if let Some(path) = plan.input {
            self.files[0] = self.backend.open(path, false, false).map_err(|_| 2)?;
        }
        if let Some(path) = plan.output {
            self.files[1] = self.backend.open(path, true, plan.append).map_err(|_| 2)?;
        }
        let (mut reader, feed) = self.pair().map_err(|_| 2)?;
        self.feed = feed;
        // Drop the empty source before allocating the next pair. With one
        // drain held by another job the shell still owns at most four ends.
        if self.files[0] == 0 {
            self.close(self.feed).map_err(|_| 2)?;
            self.feed = 0;
        }
        for (index, command) in plan.stages[..plan.count].iter().enumerate() {
            let (next, writer) = self.pair().map_err(|_| 2)?;
            match self.backend.spawn(command, reader, writer) {
                Ok(child) => {
                    self.forget(reader);
                    self.forget(writer);
                    self.children[index] = child;
                }
                Err(_) => {
                    self.report.failed_stage = Some((index + 1) as u8);
                    return Err(125);
                }
            }
            reader = next;
        }
        self.drain = reader;
        Ok(())
    }

    /// Perform one bounded controller turn, returning a report only after cleanup.
    /// At most one input read/write, stream read and output acknowledgement,
    /// and three child status/reap attempts occur before any terminal cleanup.
    /// Cleanup adds at most four endpoint closes, three kill/reap attempts and
    /// two file closes. Control is checked first, even with pending output.
    /// The 4,096-turn budget spans resumptions.
    #[inline(never)]
    pub fn step(&mut self) -> Option<Report> {
        self.pump(true)
    }

    fn pump(&mut self, foreground: bool) -> Option<Report> {
        if self.count == 0 {
            return Some(self.report);
        }
        if self.turns == 0 {
            return Some(self.finish(124));
        }
        self.turns -= 1;
        match self.turn(foreground) {
            Ok(Some(status)) => Some(self.finish(status)),
            Ok(None) => None,
            Err(_) => Some(self.finish(2)),
        }
    }

    fn turn(&mut self, foreground: bool) -> Result<Option<u8>, Error> {
        if foreground && self.backend.poll_interrupt()? {
            self.cancel_waits();
            return Ok(Some(130));
        }
        let mut feed = self.feed;
        if feed != 0 {
            if self.offset == self.pending {
                let pending = self.backend.file_read(self.files[0], &mut self.input)?;
                if pending > self.input.len() {
                    return Err(Error::Failed);
                }
                self.pending = pending as u8;
                self.offset = 0;
                if self.pending == 0 {
                    self.close(feed)?;
                    feed = 0;
                }
            }
            if feed != 0 {
                match self.backend.write(
                    feed,
                    &self.input[self.offset as usize..self.pending as usize],
                ) {
                    Ok(n) if n != 0 && n <= (self.pending - self.offset) as usize => {
                        self.offset += n as u8
                    }
                    Err(Error::Pending) => {}
                    Err(Error::BrokenPeer) => {
                        self.close(feed)?;
                        feed = 0;
                    }
                    _ => return Err(Error::Failed),
                }
            }
        }
        self.feed = feed;
        let mut drain = self.drain;
        // Keep an acknowledged output prefix until its entire record is sent.
        // Do not read new bytes into a record being partially acknowledged.
        if drain != 0 && self.written == 0 && (self.output_length as usize) < self.output.len() {
            match self
                .backend
                .read(drain, &mut self.output[self.output_length as usize..])
            {
                Ok(0) => {
                    self.close(drain)?;
                    drain = 0;
                }
                Ok(n) if n <= self.output.len() - self.output_length as usize => {
                    self.output_length += n as u8
                }
                Err(Error::Pending) => {}
                _ => return Err(Error::Failed),
            }
        }
        self.drain = drain;
        // Coalesce small reads, but acknowledge output at most once per turn.
        if (self.output_length as usize == self.output.len() || drain == 0 || self.written != 0)
            && self.output_length != 0
        {
            let count = self.backend.output(
                self.files[1],
                &mut self.output[self.written as usize..self.output_length as usize],
            )?;
            if count == 0 || count > (self.output_length - self.written) as usize {
                return Err(Error::Failed);
            }
            self.written += count as u8;
            if self.written == self.output_length {
                self.output_length = 0;
                self.written = 0;
            }
        }
        // A partial output record must drain before completion/status polling.
        if self.output_length != 0 {
            return Ok(None);
        }
        let mut all_done = true;
        let mut parked = 0;
        let mut sleeping = 0;
        for index in 0..self.count as usize {
            let child = self.children[index];
            if child == 0 {
                continue;
            }
            match self.backend.state(child)? {
                State::Done(_) => {
                    self.report.stages[index] = Some(self.backend.reap(child)?);
                    self.children[index] = 0;
                }
                state => {
                    all_done = false;
                    parked += u8::from(state == State::Parked);
                    sleeping += u8::from(state == State::Sleeping);
                }
            }
        }
        if all_done && drain == 0 {
            return self.report.stages[self.count as usize - 1]
                .map(Some)
                .ok_or(Error::Failed);
        }
        if foreground
            && parked + sleeping == self.count
            && parked == self.count - 1
            && sleeping == 1
        {
            match core::mem::replace(&mut self.observation, Observation::None) {
                Observation::Hold => {
                    if self.backend.interrupt() {
                        self.cancel_waits();
                        return Ok(Some(130));
                    }
                }
                Observation::Death => self.backend.peer_parked(),
                Observation::None => {}
            }
        }
        Ok(None)
    }

    #[inline(never)]
    fn close_handles(backend: &mut B, handles: &mut [u64]) -> bool {
        let mut clean = true;
        for handle in handles {
            if *handle != 0 {
                if backend.close(*handle) {
                    *handle = 0;
                } else {
                    clean = false;
                }
            }
        }
        clean
    }

    fn cleanup(&mut self) -> bool {
        let mut clean = Self::close_handles(self.backend, &mut self.ends);
        for (index, child) in self.children.iter_mut().enumerate() {
            if *child != 0 {
                self.backend.kill(*child);
                match self.backend.reap(*child) {
                    Ok(code) => {
                        self.report.stages[index] = Some(code);
                        *child = 0;
                    }
                    Err(_) => clean = false,
                }
            }
        }
        clean &= Self::close_handles(self.backend, &mut self.files);
        clean
    }
}

impl<B: Backend> Drop for Job<'_, B> {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[inline(never)]
pub fn run(plan: &Plan<'_>, backend: &mut impl Backend) -> Report {
    let mut job = Job::start(plan, backend);
    loop {
        if let Some(report) = job.step() {
            return report;
        }
        job.backend.pause();
    }
}

/// One shell-local slot. Children are controlled only through the handles in
/// the job. A number from a previous launch can never select a later job.
pub struct Background<'a, B: Backend> {
    job: Job<'a, B>,
    last_id: u64,
    occupied: bool,
    paused: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LaunchError {
    Busy,
    RedirectRequired,
    Exhausted,
    Failed(Report),
}

impl<'a, B: Backend> Background<'a, B> {
    pub fn new(backend: &'a mut B) -> Self {
        Self {
            job: Job::idle(backend),
            last_id: 0,
            occupied: false,
            paused: false,
        }
    }

    pub fn launch(&mut self, plan: &Plan<'_>) -> Result<u64, LaunchError> {
        if self.occupied {
            return Err(LaunchError::Busy);
        }
        if plan.output.is_none() {
            return Err(LaunchError::RedirectRequired);
        }
        let id = self.last_id.checked_add(1).ok_or(LaunchError::Exhausted)?;
        // Retry any outstanding cleanup before reusing handle slots.
        if !self.job.cleanup() {
            return Err(LaunchError::Exhausted);
        }
        self.job.launch(plan);
        if self.job.count == 0 {
            return Err(LaunchError::Failed(self.job.report));
        }
        self.last_id = id;
        self.paused = false;
        self.occupied = true;
        Ok(id)
    }

    pub fn status(&self) -> Option<(u64, Option<Report>)> {
        self.occupied.then_some((
            self.last_id,
            (self.job.count == 0).then_some(self.job.report),
        ))
    }

    /// Return whether the caller should schedule another timed input wait.
    pub fn advance(&mut self) -> bool {
        self.occupied && !self.paused && self.job.pump(false).is_none()
    }

    fn suspend(&mut self, paused: bool) -> bool {
        if self.job.count == 0 {
            return false;
        }
        if self.paused != paused {
            for child in self.job.children {
                if child != 0 && !self.job.backend.suspend(child, paused) {
                    // Do not leave a half-resumed group or lose its report.
                    self.job.finish(2);
                    self.paused = false;
                    return false;
                }
            }
            self.paused = paused;
        }
        true
    }

    /// The caller arms the console latch before foregrounding a live job.
    /// A completed result can be collected without performing any further I/O.
    pub fn collect(&mut self, id: u64, cancel: bool) -> Option<Report> {
        self.collect_with(id, cancel, || {})
    }

    fn collect_with(&mut self, id: u64, cancel: bool, mut advance: impl FnMut()) -> Option<Report> {
        if !self.occupied || self.last_id != id {
            return None;
        }
        let report = if cancel {
            self.job.interrupt()
        } else {
            if self.paused {
                self.suspend(false);
            }
            self.job.foreground();
            loop {
                if let Some(report) = self.job.step() {
                    break report;
                }
                advance();
                self.job.backend.pause();
            }
        };
        self.occupied = false;
        Some(report)
    }
}

/// Session IDs never depend on slot order or the lifetime of a child handle.
pub struct Table<'a, B: Backend> {
    slots: [Background<'a, B>; 2],
    last_id: u64,
}

impl<'a, B: Backend> Table<'a, B> {
    pub fn new(backends: &'a mut [B; 2]) -> Self {
        let [a, b] = backends;
        Self {
            slots: [Background::new(a), Background::new(b)],
            last_id: 0,
        }
    }

    // Each setup needs a reader and the next pair, plus a feed for
    // redirected input. Reject known exhaustion before truncating output.
    #[inline(never)]
    pub fn fits(&self, plan: &Plan<'_>) -> bool {
        let mut ends = usize::from(plan.input.is_some());
        for slot in &self.slots {
            if slot.job.count != 0 {
                ends += usize::from(slot.job.feed != 0) + usize::from(slot.job.drain != 0);
            }
        }
        ends <= 1
    }

    pub fn launch(&mut self, plan: &Plan<'_>) -> Result<u64, LaunchError> {
        let fits = self.fits(plan);
        let slot = self
            .slots
            .iter_mut()
            .find(|s| !s.occupied)
            .ok_or(LaunchError::Busy)?;
        if !fits {
            return Err(LaunchError::Exhausted);
        }
        slot.last_id = self.last_id;
        self.last_id = slot.launch(plan)?;
        Ok(self.last_id)
    }

    pub fn advance(&mut self) -> bool {
        self.slots[0].advance() | self.slots[1].advance()
    }

    pub fn records(&self) -> impl Iterator<Item = (u64, Option<&Report>, bool)> {
        self.slots.iter().filter(|s| s.occupied).map(|s| {
            (
                s.last_id,
                (s.job.count == 0).then_some(&s.job.report),
                s.paused,
            )
        })
    }

    pub fn suspend(&mut self, id: u64, paused: bool) -> bool {
        self.select(id)
            .is_some_and(|(slot, _)| slot.suspend(paused))
    }

    /// One immediate turn followed by at most the requested sleep budget.
    /// The input latch remains disarmed. A timeout preserves the record.
    pub fn wait_for(&mut self, id: u64, ticks: u64) -> Result<Option<Report>, Error> {
        if ticks > 1000 {
            return Err(Error::Failed);
        }
        let (slot, peer) = self.select(id).ok_or(Error::Failed)?;
        for turn in 0..=ticks {
            if turn != 0 {
                slot.job.backend.pause();
            }
            peer.advance();
            if !slot.paused {
                if let Some(report) = slot.job.pump(false) {
                    slot.occupied = false;
                    return Ok(Some(report));
                }
            }
        }
        Ok(None)
    }

    pub fn id_at(&self, index: usize) -> Option<u64> {
        let slot = self.slots.get(index)?;
        slot.occupied.then_some(slot.last_id)
    }

    pub fn live(&mut self, id: u64) -> Option<bool> {
        Some(self.select(id)?.0.job.count != 0)
    }

    fn select(&mut self, id: u64) -> Option<(&mut Background<'a, B>, &mut Background<'a, B>)> {
        let [a, b] = &mut self.slots;
        if a.occupied && a.last_id == id {
            Some((a, b))
        } else if b.occupied && b.last_id == id {
            Some((b, a))
        } else {
            None
        }
    }

    pub fn collect(&mut self, id: u64, cancel: bool) -> Option<Report> {
        let (selected, peer) = self.select(id)?;
        selected.collect_with(id, cancel, || {
            peer.advance();
        })
    }
}

#[cfg(test)]
#[path = "pipeline_run_tests.rs"]
mod tests;
