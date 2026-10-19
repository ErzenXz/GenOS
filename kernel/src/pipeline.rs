//! Cooperative pipeline lifecycle over C1 streams. Not a process scheduler or ABI.
use crate::{
    capability::HandleTable,
    stream::{StreamError, StreamPool},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Pending,
    Exit(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipelineError {
    Stream(StreamError),
    Start { stage: usize, status: u8 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StageTerminationError {
    InvalidStage,
    AlreadyFinished,
}

/// Stages must do bounded, nonblocking work per poll and retry partial I/O.
/// `stop` releases external resources, including after a failed `start`.
pub trait Stage {
    fn start(&mut self) -> Result<(), u8> {
        Ok(())
    }
    fn poll(&mut self, io: &mut StageIo<'_>) -> Progress;
    fn stop(&mut self);
}

/// Stream handles never escape their owning pipeline. External input/output
/// redirection belongs to the first/last stage, whose stop hook closes it.
pub struct StageIo<'a> {
    pool: &'a mut StreamPool<3, 32>,
    registry: &'a HandleTable<2>,
    owner: u64,
    input: Option<u64>,
    output: Option<u64>,
}

impl StageIo<'_> {
    pub fn read(&mut self, bytes: &mut [u8]) -> Result<usize, StreamError> {
        self.pool.read(
            self.registry,
            self.owner,
            self.input.ok_or(StreamError::InvalidHandle)?,
            bytes,
        )
    }
    pub fn write(&mut self, bytes: &[u8]) -> Result<usize, StreamError> {
        self.pool.write(
            self.registry,
            self.owner,
            self.output.ok_or(StreamError::InvalidHandle)?,
            bytes,
        )
    }
}

/// At most four stages, three 32-byte pipes and two handles per stage.
/// All pipes are admitted before starting any stage. Each step polls every live
/// stage once; it never waits for a producer to finish before running consumers.
/// The last stage determines normal exit status, even after an upstream error.
/// Cancellation returns 130 and stops every stage. Drop follows the same cleanup.
pub struct Pipeline<T: Stage, const N: usize> {
    stages: [T; N],
    pool: StreamPool<3, 32>,
    registries: [HandleTable<2>; N],
    input: [Option<u64>; N],
    output: [Option<u64>; N],
    statuses: [Option<u8>; N],
    started: [bool; N],
    terminal_status: Option<u8>,
}

impl<T: Stage, const N: usize> Pipeline<T, N> {
    pub fn new(stages: [T; N]) -> Result<Self, PipelineError> {
        let mut job = Self {
            stages,
            pool: StreamPool::new(),
            registries: core::array::from_fn(|_| HandleTable::new()),
            input: [None; N],
            output: [None; N],
            statuses: [None; N],
            started: [false; N],
            terminal_status: None,
        };
        if N == 0 || N > 4 {
            return Err(PipelineError::Stream(StreamError::Exhausted));
        }
        for i in 0..N - 1 {
            let (left, right) = job.registries.split_at_mut(i + 1);
            let (read, write) = job
                .pool
                .create(
                    ((i + 2) as u64, &mut right[0]),
                    ((i + 1) as u64, &mut left[i]),
                )
                .map_err(PipelineError::Stream)?;
            job.output[i] = Some(write);
            job.input[i + 1] = Some(read);
        }
        for i in 0..N {
            // The failed start may have acquired external resources as well.
            job.started[i] = true;
            if let Err(status) = job.stages[i].start() {
                return Err(PipelineError::Start { stage: i, status });
            }
        }
        Ok(job)
    }

    fn finish(&mut self, i: usize, status: u8) {
        self.pool
            .close_owner(&mut self.registries[i], (i + 1) as u64);
        if self.started[i] {
            self.started[i] = false;
            self.stages[i].stop();
        }
        self.statuses[i] = Some(status);
    }

    /// None means runnable or blocked; the caller must yield between steps.
    pub fn step(&mut self) -> Option<u8> {
        for i in 0..N {
            if self.statuses[i].is_some() {
                continue;
            }
            let mut io = StageIo {
                pool: &mut self.pool,
                registry: &self.registries[i],
                owner: (i + 1) as u64,
                input: self.input[i],
                output: self.output[i],
            };
            if let Progress::Exit(status) = self.stages[i].poll(&mut io) {
                self.finish(i, status);
            }
        }
        self.status()
    }

    pub fn status(&self) -> Option<u8> {
        if self.statuses.iter().any(Option::is_none) {
            return None;
        }
        self.terminal_status
            .or_else(|| self.statuses.last().copied().flatten())
    }

    /// Terminal outcomes by pipeline-local stage index. A finished stage never
    /// becomes live again; callers must still authenticate external identities.
    pub fn stage_statuses(&self) -> &[Option<u8>; N] {
        &self.statuses
    }

    pub fn cancel(&mut self) -> u8 {
        self.terminate(130)
    }

    /// Retire one stage without polling it again. Its readers lose their writer
    /// but may drain buffered bytes; its writers observe BrokenPeer. Remaining
    /// stages still run and the last stage still determines the normal result.
    /// The caller supplies a pipeline-local index, not a process identity: a
    /// future process adapter must authenticate death notifications separately.
    pub fn terminate_stage(
        &mut self,
        stage: usize,
        status: u8,
    ) -> Result<(), StageTerminationError> {
        let previous = self
            .statuses
            .get(stage)
            .ok_or(StageTerminationError::InvalidStage)?;
        if previous.is_some() {
            return Err(StageTerminationError::AlreadyFinished);
        }
        self.finish(stage, status);
        Ok(())
    }

    /// Stop the whole pipeline without polling a blocked stage again. A caller
    /// can distinguish interruption (130) from kill (137). Finished results are
    /// immutable; every unfinished stage loses its stream authority immediately.
    pub fn terminate(&mut self, status: u8) -> u8 {
        if let Some(status) = self.status() {
            return status;
        }
        self.terminal_status = Some(status);
        for i in 0..N {
            if self.statuses[i].is_none() {
                self.finish(i, status);
            }
        }
        status
    }
}

impl<T: Stage, const N: usize> Drop for Pipeline<T, N> {
    fn drop(&mut self) {
        for i in 0..N {
            self.finish(i, 130);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc, vec::Vec};

    struct Task {
        role: u8,
        bytes: Rc<RefCell<Vec<u8>>>,
        stopped: Rc<RefCell<usize>>,
        offset: usize,
        pending: Option<u8>,
        tick: usize,
        delay: usize,
        limit: usize,
        failure: bool,
    }

    impl Stage for Task {
        fn start(&mut self) -> Result<(), u8> {
            if self.failure {
                Err(9)
            } else {
                Ok(())
            }
        }
        fn poll(&mut self, io: &mut StageIo<'_>) -> Progress {
            self.tick += 1;
            if self.role == 0 {
                let bytes = self.bytes.borrow();
                if self.offset == bytes.len() {
                    return Progress::Exit(7);
                }
                match io.write(&bytes[self.offset..]) {
                    Ok(n) => self.offset += n,
                    Err(StreamError::WouldBlock) => {}
                    Err(StreamError::BrokenPeer) => return Progress::Exit(141),
                    other => panic!("unexpected write {other:?}"),
                }
            } else {
                if self.offset == self.limit {
                    return Progress::Exit(0);
                }
                // Slow consumers must allow writers to fill and block repeatedly.
                if !self.tick.is_multiple_of(self.delay) {
                    return Progress::Pending;
                }
                if self.role == 1 {
                    if let Some(byte) = self.pending {
                        match io.write(&[byte]) {
                            Ok(1) => self.pending = None,
                            Err(StreamError::WouldBlock) => return Progress::Pending,
                            Err(StreamError::BrokenPeer) => return Progress::Exit(141),
                            other => panic!("unexpected forwarding {other:?}"),
                        }
                    }
                }
                let mut byte = [0];
                match io.read(&mut byte) {
                    Ok(0) => return Progress::Exit(0),
                    Ok(1) => {
                        self.offset += 1;
                        if self.role == 1 {
                            self.pending = Some(byte[0]);
                        } else {
                            self.bytes.borrow_mut().push(byte[0]);
                        }
                    }
                    Err(StreamError::WouldBlock) => {}
                    other => panic!("unexpected read {other:?}"),
                }
            }
            Progress::Pending
        }
        fn stop(&mut self) {
            *self.stopped.borrow_mut() += 1;
        }
    }

    fn task(role: u8, bytes: Rc<RefCell<Vec<u8>>>) -> Task {
        Task {
            role,
            bytes,
            stopped: Rc::new(RefCell::new(0)),
            offset: 0,
            pending: None,
            tick: 0,
            delay: 5,
            limit: usize::MAX,
            failure: false,
        }
    }

    fn fixture() -> [Task; 3] {
        [
            task(
                0,
                Rc::new(RefCell::new((0..1024).map(|n| n as u8).collect())),
            ),
            task(1, Rc::new(RefCell::new(Vec::new()))),
            task(2, Rc::new(RefCell::new(Vec::new()))),
        ]
    }

    fn complete<const N: usize>(job: &mut Pipeline<Task, N>) -> u8 {
        for _ in 0..20000 {
            if let Some(status) = job.step() {
                return status;
            }
        }
        panic!("pipeline did not return within bounded test deadline");
    }

    fn clean<const N: usize>(job: &Pipeline<Task, N>) {
        assert_eq!(job.pool.live_streams(), 0);
        assert!(job.registries.iter().all(HandleTable::is_empty));
        assert!(job.stages.iter().all(|t| *t.stopped.borrow() == 1));
    }

    #[test]
    fn three_stage_slow_transfer_exceeds_every_buffer_and_last_status_wins() {
        for _ in 0..16 {
            let stages = fixture();
            let expected = stages[0].bytes.borrow().clone();
            let output = stages[2].bytes.clone();
            let mut job = Pipeline::new(stages).unwrap();
            assert_eq!(complete(&mut job), 0); // producer exits 7
            assert_eq!(*output.borrow(), expected);
            assert_eq!(job.statuses, [Some(7), Some(0), Some(0)]);
            clean(&job);
            assert_eq!(job.step(), Some(0));
            assert_eq!(job.cancel(), 0);
            clean(&job);
        }
    }

    fn four_stages() -> [Task; 4] {
        let [source, relay, sink] = fixture();
        [
            source,
            relay,
            task(1, Rc::new(RefCell::new(Vec::new()))),
            sink,
        ]
    }

    #[test]
    fn four_stage_capacity_transfers_and_cancels_with_every_pipe_full() {
        let stages = four_stages();
        let expected = stages[0].bytes.borrow().clone();
        let output = stages[3].bytes.clone();
        let mut job = Pipeline::new(stages).unwrap();
        assert_eq!(job.pool.live_streams(), 3);
        assert_eq!(complete(&mut job), 0);
        assert_eq!(*output.borrow(), expected);
        clean(&job);

        let mut stages = four_stages();
        stages[3].delay = usize::MAX;
        let mut job = Pipeline::new(stages).unwrap();
        for _ in 0..400 {
            assert_eq!(job.step(), None);
        }
        assert_eq!(job.stages.each_ref().map(|s| s.offset), [98, 66, 33, 0]);
        assert_eq!(job.stages[1].pending, Some(65));
        assert_eq!(job.stages[2].pending, Some(32));
        // Establish full queues directly; cancellation must not poll them again.
        for i in 0..3 {
            assert_eq!(
                job.pool.write(
                    &job.registries[i],
                    (i + 1) as u64,
                    job.output[i].unwrap(),
                    &[0],
                ),
                Err(StreamError::WouldBlock)
            );
        }
        let polls = job.stages.each_ref().map(|s| s.tick);
        assert_eq!(job.cancel(), 130);
        assert_eq!(job.step(), Some(130));
        assert_eq!(job.stages.each_ref().map(|s| s.tick), polls);
        clean(&job);
    }

    #[test]
    fn early_consumer_exit_propagates_broken_peer_and_returns() {
        let mut stages = fixture();
        stages[2].limit = 3;
        let output = stages[2].bytes.clone();
        let mut job = Pipeline::new(stages).unwrap();
        assert_eq!(complete(&mut job), 0);
        assert_eq!(&*output.borrow(), &[0, 1, 2]);
        assert_eq!(job.statuses, [Some(141), Some(141), Some(0)]);
        clean(&job);
    }

    #[test]
    fn cancellation_and_drop_close_full_pipes_and_stop_once() {
        let mut job = Pipeline::new(fixture()).unwrap();
        assert_eq!(job.step(), None);
        assert_eq!(job.step(), None); // producer blocked on full first pipe
        assert_eq!(job.cancel(), 130);
        assert_eq!(job.step(), Some(130));
        clean(&job);
        let stops = core::array::from_fn::<_, 3, _>(|i| job.stages[i].stopped.clone());
        drop(job);
        assert!(stops.iter().all(|s| *s.borrow() == 1));
        let mut job = Pipeline::new(fixture()).unwrap();
        job.step();
        let stops = core::array::from_fn::<_, 3, _>(|i| job.stages[i].stopped.clone());
        drop(job);
        assert!(stops.iter().all(|s| *s.borrow() == 1));
    }

    #[test]
    fn kill_closes_full_pipes_and_preserves_finished_stage_and_job_status() {
        let mut stages = fixture();
        stages[2].limit = 0;
        let mut job = Pipeline::new(stages).unwrap();
        assert_eq!(job.step(), None);
        assert_eq!(job.statuses[2], Some(0));
        assert_eq!(job.terminate(137), 137);
        assert_eq!(job.statuses, [Some(137), Some(137), Some(0)]);
        assert_eq!(job.step(), Some(137));
        assert_eq!(job.cancel(), 137);
        assert_eq!(job.terminate(9), 137);
        clean(&job);
    }

    #[test]
    fn terminated_middle_stage_breaks_full_upstream_and_drains_full_downstream() {
        let mut stages = fixture();
        stages[2].delay = usize::MAX;
        let output = stages[2].bytes.clone();
        let mut job = Pipeline::new(stages).unwrap();
        for _ in 0..200 {
            assert_eq!(job.step(), None);
        }
        // Both 32-byte pipes are full, and the relay owns another pending byte.
        assert_eq!(job.stages[0].offset, 65);
        assert_eq!(job.stages[1].offset, 33);
        assert_eq!(job.stages[1].pending, Some(32));
        assert!(output.borrow().is_empty());
        let polls = job.stages[1].tick;
        assert_eq!(job.terminate_stage(1, 137), Ok(()));
        assert_eq!(job.status(), None);
        assert!(job.registries[1].is_empty());
        assert_eq!(*job.stages[1].stopped.borrow(), 1);
        job.stages[2].delay = 5;
        assert_eq!(complete(&mut job), 0);
        assert_eq!(*output.borrow(), (0..32).collect::<Vec<u8>>());
        assert_eq!(job.statuses, [Some(141), Some(137), Some(0)]);
        assert_eq!(job.stages[1].tick, polls);
        clean(&job);
    }

    #[test]
    fn terminating_each_stage_returns_and_rejects_invalid_or_repeated_notifications() {
        for terminated in 0..3 {
            let mut job = Pipeline::new(fixture()).unwrap();
            assert_eq!(job.step(), None);
            assert_eq!(job.step(), None); // full upstream, empty downstream
            for invalid in [3, usize::MAX] {
                assert_eq!(
                    job.terminate_stage(invalid, 99),
                    Err(StageTerminationError::InvalidStage)
                );
            }
            assert_eq!(job.statuses, [None; 3]);
            assert_eq!(job.pool.live_streams(), 2);
            assert!(job.stages.iter().all(|t| *t.stopped.borrow() == 0));
            let polls = job.stages[terminated].tick;
            assert_eq!(job.terminate_stage(terminated, 137), Ok(()));
            assert_eq!(
                job.terminate_stage(terminated, 99),
                Err(StageTerminationError::AlreadyFinished)
            );
            let result = if terminated == 2 { 137 } else { 0 };
            assert_eq!(complete(&mut job), result);
            assert_eq!(job.stages[terminated].tick, polls);
            assert_eq!(job.statuses[terminated], Some(137));
            clean(&job);
            for stage in 0..3 {
                assert_eq!(
                    job.terminate_stage(stage, 99),
                    Err(StageTerminationError::AlreadyFinished)
                );
            }
            assert_eq!(job.cancel(), result);
            assert_eq!(job.step(), Some(result));
            clean(&job);
        }
    }

    #[test]
    fn terminating_single_stage_and_canceling_after_partial_death_stop_once() {
        let mut job = Pipeline::new([task(0, Rc::new(RefCell::new(Vec::new())))]).unwrap();
        assert_eq!(job.terminate_stage(0, 137), Ok(()));
        assert_eq!(job.step(), Some(137));
        assert_eq!(job.cancel(), 137);
        assert_eq!(job.pool.live_streams(), 0);
        let stop = job.stages[0].stopped.clone();
        drop(job);
        assert_eq!(*stop.borrow(), 1);

        for drop_pending in [false, true] {
            let mut job = Pipeline::new(fixture()).unwrap();
            job.step();
            assert_eq!(job.terminate_stage(1, 139), Ok(()));
            let stops = job.stages.each_ref().map(|t| t.stopped.clone());
            if !drop_pending {
                assert_eq!(job.cancel(), 130);
                assert_eq!(job.statuses, [Some(130), Some(139), Some(130)]);
                clean(&job);
            }
            drop(job);
            assert!(stops.iter().all(|s| *s.borrow() == 1));
        }
    }

    #[test]
    fn every_partial_start_failure_stops_only_attempted_stages() {
        for failed in 0..4 {
            let mut stages = four_stages();
            stages[failed].failure = true;
            let stops = stages.each_ref().map(|s| s.stopped.clone());
            assert!(matches!(Pipeline::new(stages),
                Err(PipelineError::Start { stage, status: 9 }) if stage == failed));
            for (i, stop) in stops.iter().enumerate() {
                assert_eq!(*stop.borrow(), usize::from(i <= failed));
            }
        }
    }

    #[test]
    fn stage_budget_rejects_before_start_and_single_stage_has_no_pipe() {
        let stages =
            core::array::from_fn::<_, 5, _>(|_| task(2, Rc::new(RefCell::new(Vec::new()))));
        let stops = stages.each_ref().map(|t| t.stopped.clone());
        assert!(matches!(
            Pipeline::new(stages),
            Err(PipelineError::Stream(StreamError::Exhausted))
        ));
        assert!(stops.iter().all(|s| *s.borrow() == 0));
        assert!(matches!(
            Pipeline::<Task, 0>::new([]),
            Err(PipelineError::Stream(StreamError::Exhausted))
        ));
        let mut stage = task(2, Rc::new(RefCell::new(Vec::new())));
        stage.limit = 0;
        let mut job = Pipeline::new([stage]).unwrap();
        assert_eq!(job.pool.live_streams(), 0);
        assert_eq!(job.step(), Some(0));
    }
}
