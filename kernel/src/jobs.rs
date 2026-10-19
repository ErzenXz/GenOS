//! Bounded cooperative job ownership. Not wired to the process manager or shell.
use crate::pipeline::{Pipeline, PipelineError, Stage, StageTerminationError};

/// Session-local identity, never recycled during a table's lifetime. This is
/// bookkeeping, not a process capability or an identifier for another table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobId(u64);

impl JobId {
    pub fn value(self) -> u64 {
        self.0
    }
}

/// Backend operations must be bounded, infallible and nonblocking, including
/// during Drop. None assigns input to the shell; Some assigns it to that job.
/// Mode is an opaque complete snapshot. The backend owns actual input routing
/// and rendering; implementing this trait alone does not connect serial input.
pub trait Terminal {
    type Mode: Copy;
    fn mode(&self) -> Self::Mode;
    fn set_mode(&mut self, mode: Self::Mode);
    fn set_owner(&mut self, owner: Option<JobId>);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobError {
    InvalidCapacity,
    Full,
    IdExhausted,
    UnknownJob,
    Finished,
    StillRunning,
    ForegroundBusy,
    NotForeground,
    Stage(StageTerminationError),
    Pipeline(PipelineError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobInfo {
    pub id: JobId,
    pub foreground: bool,
    pub status: Option<u8>,
}

struct Record<T: Stage, const N: usize, M: Copy> {
    id: JobId,
    pipeline: Pipeline<T, N>,
    mode: Option<M>,
    mode_owner: Option<usize>,
}

/// One to four retained records, each with one to four cooperative stages.
/// Finished jobs retain capacity until reaped. Background means continuing to
/// run without interactive input, not POSIX suspension. All calls are serialized
/// by the owner; neither stages nor the terminal may block inside a call.
pub struct JobTable<T: Stage, const N: usize, const J: usize, B: Terminal> {
    records: [Option<Record<T, N, B::Mode>>; J],
    next_id: Option<u64>,
    foreground: Option<JobId>,
    shell_mode: Option<B::Mode>,
    terminal: B,
}

impl<T: Stage, const N: usize, const J: usize, B: Terminal> JobTable<T, N, J, B> {
    /// The backend must initially belong to the shell.
    pub fn new(terminal: B) -> Result<Self, JobError> {
        if J == 0 || J > 4 || N == 0 || N > 4 {
            return Err(JobError::InvalidCapacity);
        }
        Ok(Self {
            records: core::array::from_fn(|_| None),
            next_id: Some(1),
            foreground: None,
            shell_mode: None,
            terminal,
        })
    }

    fn index(&self, id: JobId) -> Result<usize, JobError> {
        self.records
            .iter()
            .position(|record| record.as_ref().is_some_and(|record| record.id == id))
            .ok_or(JobError::UnknownJob)
    }

    pub fn jobs(&self) -> [Option<JobInfo>; J] {
        core::array::from_fn(|i| {
            self.records[i].as_ref().map(|record| JobInfo {
                id: record.id,
                foreground: self.foreground == Some(record.id),
                status: record.pipeline.status(),
            })
        })
    }

    pub fn foreground(&self) -> Option<JobId> {
        self.foreground
    }

    pub fn terminal(&self) -> &B {
        &self.terminal
    }

    /// Admission precedes every start hook and terminal change. Failed pipeline
    /// construction uses its existing partial-start rollback; no record escapes.
    pub fn launch(&mut self, stages: [T; N], foreground: bool) -> Result<JobId, JobError> {
        if foreground && self.foreground.is_some() {
            return Err(JobError::ForegroundBusy);
        }
        let slot = self
            .records
            .iter()
            .position(Option::is_none)
            .ok_or(JobError::Full)?;
        let id = JobId(self.next_id.ok_or(JobError::IdExhausted)?);
        let pipeline = Pipeline::new(stages).map_err(JobError::Pipeline)?;
        self.next_id = id.0.checked_add(1);
        self.records[slot] = Some(Record {
            id,
            pipeline,
            mode: None,
            mode_owner: None,
        });
        if foreground {
            self.fg(id)?;
        }
        Ok(id)
    }

    pub fn fg(&mut self, id: JobId) -> Result<(), JobError> {
        let slot = self.index(id)?;
        let record = self.records[slot].as_ref().unwrap();
        if record.pipeline.status().is_some() {
            return Err(JobError::Finished);
        }
        if let Some(current) = self.foreground {
            return if current == id {
                Ok(())
            } else {
                Err(JobError::ForegroundBusy)
            };
        }
        let shell_mode = self.terminal.mode();
        self.shell_mode = Some(shell_mode);
        self.terminal.set_mode(record.mode.unwrap_or(shell_mode));
        self.foreground = Some(id);
        self.terminal.set_owner(Some(id));
        Ok(())
    }

    fn release_terminal(&mut self) {
        if let Some(id) = self.foreground.take() {
            if let Ok(slot) = self.index(id) {
                let record = self.records[slot].as_mut().unwrap();
                record.mode = record.mode_owner.map(|_| self.terminal.mode());
            }
            // Revoke input before restoring the shell's exact saved mode.
            self.terminal.set_owner(None);
            self.terminal.set_mode(self.shell_mode.take().unwrap());
        }
    }

    pub fn bg(&mut self, id: JobId) -> Result<(), JobError> {
        let slot = self.index(id)?;
        if self.records[slot]
            .as_ref()
            .unwrap()
            .pipeline
            .status()
            .is_some()
        {
            return Err(JobError::Finished);
        }
        if self.foreground == Some(id) {
            self.release_terminal();
        }
        Ok(())
    }

    /// Only a live stage of the foreground job may change terminal mode. The
    /// last changer owns that mode until it exits, dies or another stage changes
    /// it. These are logical identities; a future ABI must authenticate callers.
    pub fn set_mode(&mut self, id: JobId, stage: usize, mode: B::Mode) -> Result<(), JobError> {
        let slot = self.index(id)?;
        let record = self.records[slot].as_mut().unwrap();
        match record.pipeline.stage_statuses().get(stage) {
            None => return Err(JobError::Stage(StageTerminationError::InvalidStage)),
            Some(Some(_)) => return Err(JobError::Stage(StageTerminationError::AlreadyFinished)),
            Some(None) => {}
        }
        if self.foreground != Some(id) {
            return Err(JobError::NotForeground);
        }
        record.mode_owner = Some(stage);
        self.terminal.set_mode(mode);
        Ok(())
    }

    /// Restore the baseline when the last mode changer retires, even if its
    /// siblings are still pending. The pipeline retains foreground input until
    /// it finishes or is backgrounded/interrupted. A dead background mode owner
    /// must not resurrect its saved mode on the next foreground acquisition.
    fn restore_retired_mode(&mut self, slot: usize) {
        let record = self.records[slot].as_mut().unwrap();
        if record
            .mode_owner
            .is_some_and(|stage| record.pipeline.stage_statuses()[stage].is_some())
        {
            record.mode_owner = None;
            record.mode = None;
            if self.foreground == Some(record.id) && record.pipeline.status().is_none() {
                self.terminal.set_mode(self.shell_mode.unwrap());
            }
        }
    }

    /// Trusted owner notification of one logical stage's death. Close its pipe
    /// ends and stop it once without polling again. This does not authenticate
    /// a PID/process incarnation and is not a userspace control interface.
    pub fn terminate_stage(&mut self, id: JobId, stage: usize, status: u8) -> Result<(), JobError> {
        let slot = self.index(id)?;
        self.records[slot]
            .as_mut()
            .unwrap()
            .pipeline
            .terminate_stage(stage, status)
            .map_err(JobError::Stage)?;
        self.restore_retired_mode(slot);
        self.release_finished_terminal();
        Ok(())
    }

    /// One bounded poll per live stage, including background jobs. The owner
    /// must yield between calls and continue accepting control events separately.
    pub fn step(&mut self) {
        for slot in 0..J {
            if let Some(record) = self.records[slot].as_mut() {
                record.pipeline.step();
                self.restore_retired_mode(slot);
            }
        }
        self.release_finished_terminal();
    }

    fn release_finished_terminal(&mut self) {
        if let Some(id) = self.foreground {
            let slot = self.index(id).unwrap();
            if self.records[slot]
                .as_ref()
                .unwrap()
                .pipeline
                .status()
                .is_some()
            {
                self.release_terminal();
            }
        }
    }

    /// Ctrl-C targets only the foreground pipeline. It never waits for a stage
    /// to poll or acknowledge cancellation. None means the shell owns input.
    pub fn interrupt(&mut self) -> Option<JobId> {
        let id = self.foreground?;
        let slot = self.index(id).unwrap();
        self.records[slot].as_mut().unwrap().pipeline.cancel();
        self.release_terminal();
        Some(id)
    }

    pub fn kill(&mut self, id: JobId) -> Result<(), JobError> {
        let slot = self.index(id)?;
        let record = self.records[slot].as_mut().unwrap();
        if record.pipeline.status().is_some() {
            return Err(JobError::Finished);
        }
        record.pipeline.terminate(137);
        if self.foreground == Some(id) {
            self.release_terminal();
        }
        Ok(())
    }

    pub fn reap(&mut self, id: JobId) -> Result<u8, JobError> {
        let slot = self.index(id)?;
        let status = self.records[slot]
            .as_ref()
            .unwrap()
            .pipeline
            .status()
            .ok_or(JobError::StillRunning)?;
        self.records[slot] = None;
        Ok(status)
    }
}

impl<T: Stage, const N: usize, const J: usize, B: Terminal> Drop for JobTable<T, N, J, B> {
    fn drop(&mut self) {
        for record in self.records.iter_mut().flatten() {
            record.pipeline.cancel();
        }
        self.release_terminal();
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
