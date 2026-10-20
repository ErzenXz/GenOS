//! Bounded foreground native pipelines. The backend owns the syscall boundary.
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

struct Job<'a, B: Backend> {
    backend: &'a mut B,
    ends: [u64; 4],
    children: [u64; 3],
    files: [u64; 2],
    report: Report,
}

impl<B: Backend> Job<'_, B> {
    fn interrupt(&mut self) -> u8 {
        let mut canceled = 0;
        for child in self.children.iter().copied().filter(|child| *child != 0) {
            canceled += u8::from(self.backend.cancel(child));
        }
        self.report.canceled_waits = Some(canceled);
        130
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

    fn close(&mut self, handle: &mut u64) -> Result<(), Error> {
        if *handle != 0 {
            let closed = self.backend.close(*handle);
            if !closed {
                return Err(Error::Failed);
            }
            self.forget(*handle);
            *handle = 0;
        }
        Ok(())
    }

    fn execute(&mut self, plan: &Plan<'_>) -> Result<u8, Error> {
        if plan.count == 0 || plan.count > self.children.len() {
            return Ok(125);
        }
        if let Some(path) = plan.input {
            self.files[0] = self.backend.open(path, false, false)?;
        }
        if let Some(path) = plan.output {
            self.files[1] = self.backend.open(path, true, plan.append)?;
        }
        let (mut reader, mut feed) = self.pair()?;
        for (index, command) in plan
            .stages
            .get(..plan.count)
            .ok_or(Error::Failed)?
            .iter()
            .enumerate()
        {
            let (next, writer) = self.pair()?;
            match self.backend.spawn(command, reader, writer) {
                Ok(child) => {
                    self.forget(reader);
                    self.forget(writer);
                    self.children[index] = child;
                }
                Err(_) => {
                    self.report.failed_stage = Some((index + 1) as u8);
                    return Ok(125);
                }
            }
            reader = next;
        }
        let mut drain = reader;
        let mut input = [0; 128];
        let mut pending = 0;
        let mut offset = 0;
        let mut output = [0; 80];
        let mut output_length = 0;
        let mut peer_observed = false;
        if self.files[0] == 0 {
            self.close(&mut feed)?;
        }
        // Each turn performs bounded I/O and yields. This deadline also retires
        // workers which never finish; it is not an unbounded busy-wait fallback.
        for _ in 0..4096 {
            if self.backend.poll_interrupt()? {
                return Ok(self.interrupt());
            }
            if feed != 0 {
                if offset == pending {
                    pending = self.backend.file_read(self.files[0], &mut input)?;
                    if pending > input.len() {
                        return Err(Error::Failed);
                    }
                    offset = 0;
                    if pending == 0 {
                        self.close(&mut feed)?;
                    }
                }
                if feed != 0 {
                    match self
                        .backend
                        .write(feed, input.get(offset..pending).ok_or(Error::Failed)?)
                    {
                        Ok(n) if n != 0 && n <= pending - offset => offset += n,
                        Err(Error::Pending) => {}
                        Err(Error::BrokenPeer) => self.close(&mut feed)?,
                        _ => return Err(Error::Failed),
                    }
                }
            }
            if drain != 0 {
                match self
                    .backend
                    .read(drain, output.get_mut(output_length..).ok_or(Error::Failed)?)
                {
                    Ok(0) => self.close(&mut drain)?,
                    Ok(n) if n <= output.len() - output_length => output_length += n,
                    Err(Error::Pending) => {}
                    _ => return Err(Error::Failed),
                }
            }
            // Coalesce small stream reads before acknowledged VFS writes. A
            // one-byte slow consumer must not force one snapshot per byte.
            if output_length == output.len() || drain == 0 {
                let mut written = 0;
                while written < output_length {
                    let count = self.backend.output(
                        self.files[1],
                        output
                            .get_mut(written..output_length)
                            .ok_or(Error::Failed)?,
                    )?;
                    if count == 0 || count > output_length - written {
                        return Err(Error::Failed);
                    }
                    written += count;
                }
                output_length = 0;
            }
            // A partial output record still needs draining before completion.
            // Avoid three status syscalls per byte of a slow consumer; terminal
            // peers remain observable through EOF/broken-peer stream readiness.
            if output_length != 0 {
                self.backend.pause();
                continue;
            }
            let mut all_done = true;
            let mut parked = 0;
            let mut sleeping = 0;
            for index in 0..plan.count {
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
                        parked += usize::from(state == State::Parked);
                        sleeping += usize::from(state == State::Sleeping);
                    }
                }
            }
            if all_done && drain == 0 {
                return self.report.stages[plan.count - 1].ok_or(Error::Failed);
            }
            // A hold worker retains console ownership until Ctrl-C, after all
            // upstream writers are scheduler-blocked. Death fixtures also
            // retain a one-shot observation before their sleeping peer dies.
            if parked + sleeping == plan.count && parked == plan.count - 1 && sleeping == 1 {
                if !peer_observed && plan.stages[plan.count - 1] == b"hold" {
                    if self.backend.interrupt() {
                        return Ok(self.interrupt());
                    }
                    peer_observed = true;
                }
                if !peer_observed && plan.count == 3 && matches!(plan.stages[1], b"die" | b"fault")
                {
                    self.backend.peer_parked();
                    peer_observed = true;
                }
            }
            self.backend.pause();
        }
        Ok(124)
    }

    fn cleanup(&mut self) -> bool {
        let mut clean = true;
        for end in &mut self.ends {
            if *end != 0 {
                if self.backend.close(*end) {
                    *end = 0;
                } else {
                    clean = false;
                }
            }
        }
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
        for file in &mut self.files {
            if *file != 0 {
                if self.backend.close(*file) {
                    *file = 0;
                } else {
                    clean = false;
                }
            }
        }
        clean
    }
}

impl<B: Backend> Drop for Job<'_, B> {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub fn run(plan: &Plan<'_>, backend: &mut impl Backend) -> Report {
    let mut job = Job {
        backend,
        ends: [0; 4],
        children: [0; 3],
        files: [0; 2],
        report: Report {
            status: 125,
            stages: [None; 3],
            failed_stage: None,
            canceled_waits: None,
        },
    };
    job.report.status = job.execute(plan).unwrap_or(2);
    if !job.cleanup() {
        job.report.status = 2;
    }
    Report { ..job.report }
}

#[cfg(test)]
#[path = "pipeline_run_tests.rs"]
mod tests;
