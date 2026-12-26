use super::*;
use crate::pipeline;
use std::collections::{BTreeMap, VecDeque};
use std::vec::Vec;

#[derive(Clone, Copy)]
struct End {
    pipe: usize,
    reader: bool,
    parent: bool,
}
struct Child {
    reader: u64,
    writer: u64,
    pending: VecDeque<u8>,
    state: State,
    hold: bool,
}
struct Fixture {
    next: u64,
    pipes: Vec<VecDeque<u8>>,
    ends: BTreeMap<u64, End>,
    children: BTreeMap<u64, Child>,
    files: BTreeMap<u64, bool>,
    input: VecDeque<u8>,
    output: Vec<u8>,
    calls: BTreeMap<&'static str, usize>,
    fail: Option<(&'static str, usize)>,
    invalid: Option<&'static str>,
    maximum: usize,
    pauses: usize,
    interrupts: usize,
    peer_notifications: usize,
    cancellations: usize,
    interrupt: bool,
    frozen: bool,
    opened: Vec<(bool, bool)>,
    interrupt_at: Option<usize>,
    partial_at_interrupt: bool,
}
impl Fixture {
    fn new() -> Self {
        Self {
            next: 1,
            pipes: Vec::new(),
            ends: BTreeMap::new(),
            children: BTreeMap::new(),
            files: BTreeMap::new(),
            input: (0..1024).map(|i| b'a' + (i % 26) as u8).collect(),
            output: Vec::new(),
            calls: BTreeMap::new(),
            fail: None,
            invalid: None,
            maximum: 0,
            pauses: 0,
            interrupts: 0,
            peer_notifications: 0,
            cancellations: 0,
            interrupt: false,
            frozen: false,
            opened: Vec::new(),
            interrupt_at: None,
            partial_at_interrupt: false,
        }
    }
    fn failure(&mut self, operation: &'static str) -> bool {
        let count = self.calls.entry(operation).or_default();
        *count += 1;
        self.fail == Some((operation, *count))
    }
    fn read_pipe(&mut self, handle: u64, out: &mut [u8]) -> Result<usize, Error> {
        let end = *self.ends.get(&handle).ok_or(Error::Failed)?;
        assert!(end.reader);
        let writer = self.ends.values().any(|e| e.pipe == end.pipe && !e.reader);
        let bytes = &mut self.pipes[end.pipe];
        if bytes.is_empty() && writer {
            return Err(Error::Pending);
        }
        let count = out.len().min(7).min(bytes.len());
        for byte in &mut out[..count] {
            *byte = bytes.pop_front().unwrap();
        }
        Ok(count)
    }
    fn write_pipe(&mut self, handle: u64, bytes: &[u8]) -> Result<usize, Error> {
        let end = *self.ends.get(&handle).ok_or(Error::Failed)?;
        assert!(!end.reader);
        if !self.ends.values().any(|e| e.pipe == end.pipe && e.reader) {
            return Err(Error::BrokenPeer);
        }
        let queue = &mut self.pipes[end.pipe];
        if queue.len() == 32 {
            return Err(Error::Pending);
        }
        let count = bytes.len().min(3).min(32 - queue.len());
        queue.extend(&bytes[..count]);
        Ok(count)
    }
    fn retired(&self) {
        assert!(self.ends.is_empty(), "leaked endpoints");
        assert!(self.children.is_empty(), "leaked children");
        assert!(self.files.is_empty(), "leaked files");
        assert!(self.maximum <= 4);
    }
}
impl Backend for Fixture {
    fn pair(&mut self) -> Result<(u64, u64), Error> {
        if self.failure("pair") {
            return Err(Error::Failed);
        }
        let pipe = self.pipes.len();
        self.pipes.push(VecDeque::new());
        let reader = self.next;
        let writer = reader + 1;
        self.next += 2;
        self.ends.insert(
            reader,
            End {
                pipe,
                reader: true,
                parent: true,
            },
        );
        self.ends.insert(
            writer,
            End {
                pipe,
                reader: false,
                parent: true,
            },
        );
        let count = self.ends.values().filter(|e| e.parent).count();
        self.maximum = self.maximum.max(count);
        assert!(count <= 4);
        Ok((reader, writer))
    }
    fn spawn(&mut self, command: &[u8], reader: u64, writer: u64) -> Result<u64, Error> {
        if self.failure("spawn") {
            return Err(Error::Failed);
        }
        assert!(self.ends[&reader].parent && self.ends[&writer].parent);
        self.ends.get_mut(&reader).unwrap().parent = false;
        self.ends.get_mut(&writer).unwrap().parent = false;
        let child = 2000 + self.calls["spawn"] as u64;
        self.children.insert(
            child,
            Child {
                reader,
                writer,
                pending: VecDeque::new(),
                state: State::Running,
                hold: matches!(command, b"hold" | b"die" | b"fault"),
            },
        );
        Ok(child)
    }
    fn close(&mut self, handle: u64) -> bool {
        if self.failure("close") {
            return false;
        }
        self.ends.remove(&handle).is_some() || self.files.remove(&handle).is_some()
    }
    fn read(&mut self, handle: u64, out: &mut [u8]) -> Result<usize, Error> {
        if self.failure("read") {
            return Err(Error::Failed);
        }
        if self.invalid == Some("read") {
            return Ok(out.len() + 1);
        }
        self.read_pipe(handle, out)
    }
    fn write(&mut self, handle: u64, bytes: &[u8]) -> Result<usize, Error> {
        if self.failure("write") {
            return Err(Error::Failed);
        }
        if self.invalid == Some("zero_write") {
            return Ok(0);
        }
        if self.invalid == Some("write") {
            return Ok(bytes.len() + 1);
        }
        self.write_pipe(handle, bytes)
    }
    fn open(&mut self, _: &[u8], output: bool, append: bool) -> Result<u64, Error> {
        if self.failure("open") {
            return Err(Error::Failed);
        }
        self.opened.push((output, append));
        let handle = if output { 10002 } else { 10001 };
        assert!(self.files.insert(handle, output).is_none());
        Ok(handle)
    }
    fn file_read(&mut self, handle: u64, out: &mut [u8]) -> Result<usize, Error> {
        assert_eq!(self.files.get(&handle), Some(&false));
        if self.failure("file_read") {
            return Err(Error::Failed);
        }
        if self.invalid == Some("file_read") {
            return Ok(out.len() + 1);
        }
        let count = out.len().min(11).min(self.input.len());
        for byte in &mut out[..count] {
            *byte = self.input.pop_front().unwrap();
        }
        Ok(count)
    }
    fn output(&mut self, handle: u64, bytes: &mut [u8]) -> Result<usize, Error> {
        if handle != 0 {
            assert_eq!(self.files.get(&handle), Some(&true));
        }
        if self.failure("output") {
            return Err(Error::Failed);
        }
        if self.invalid == Some("output") {
            return Ok(bytes.len() + 1);
        }
        if self.invalid == Some("zero_output") {
            return Ok(0);
        }
        let count = bytes.len().min(3);
        self.output.extend_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn state(&mut self, child: u64) -> Result<State, Error> {
        if self.failure("state") {
            return Err(Error::Failed);
        }
        if self.frozen {
            return Ok(if self.children[&child].hold {
                State::Sleeping
            } else {
                State::Parked
            });
        }
        Ok(self.children[&child].state)
    }
    fn reap(&mut self, child: u64) -> Result<u8, Error> {
        if self.failure("reap") {
            return Err(Error::Failed);
        }
        let state = self.children.get(&child).ok_or(Error::Failed)?.state;
        if let State::Done(code) = state {
            self.children.remove(&child);
            Ok(code)
        } else {
            Err(Error::Pending)
        }
    }
    fn kill(&mut self, child: u64) {
        let worker = self.children.get_mut(&child).unwrap();
        self.ends.remove(&worker.reader);
        self.ends.remove(&worker.writer);
        worker.state = State::Done(137);
    }
    fn suspend(&mut self, child: u64, paused: bool) -> bool {
        assert!(self.children.contains_key(&child));
        !self.failure(if paused { "suspend" } else { "resume" })
    }
    fn delegate(&mut self, child: u64) -> bool {
        assert!(self.children.contains_key(&child));
        !self.failure("delegate")
    }
    fn cancel(&mut self, child: u64) -> bool {
        let canceled = !self.children[&child].hold;
        self.cancellations += usize::from(canceled);
        canceled
    }
    fn interrupt(&mut self) -> bool {
        self.interrupts += 1;
        self.interrupt
    }
    fn poll_interrupt(&mut self) -> Result<bool, Error> {
        if self.failure("poll_interrupt") {
            return Err(Error::Failed);
        }
        let interrupted = self.interrupt_at == Some(self.pauses);
        if interrupted {
            self.partial_at_interrupt =
                self.calls.get("read").copied().unwrap_or(0) > 0 && self.output.is_empty();
        }
        Ok(interrupted)
    }
    fn peer_parked(&mut self) {
        self.peer_notifications += 1;
    }
    fn pause(&mut self) {
        self.pauses += 1;
        if self.frozen {
            return;
        }
        let ids: Vec<_> = self.children.keys().copied().collect();
        for id in ids {
            let mut worker = self.children.remove(&id).unwrap();
            if !matches!(worker.state, State::Done(_)) {
                if worker.pending.is_empty() {
                    let mut bytes = [0; 7];
                    match self.read_pipe(worker.reader, &mut bytes) {
                        Ok(0) => {
                            worker.state = State::Done(0);
                            self.ends.remove(&worker.reader);
                            self.ends.remove(&worker.writer);
                        }
                        Ok(count) => worker.pending.extend(&bytes[..count]),
                        Err(Error::Pending) => worker.state = State::Parked,
                        _ => panic!("unexpected worker read"),
                    }
                }
                if !worker.pending.is_empty() {
                    let bytes: Vec<_> = worker.pending.iter().copied().collect();
                    match self.write_pipe(worker.writer, &bytes) {
                        Ok(count) => {
                            worker.pending.drain(..count);
                            worker.state = State::Running;
                        }
                        Err(Error::Pending) => worker.state = State::Parked,
                        _ => panic!("unexpected worker write"),
                    }
                }
            }
            self.children.insert(id, worker);
        }
    }
}

fn plan() -> pipeline::Plan<'static> {
    pipeline::parse(b"cat < /USER/I | cat | cat >> /USER/O").unwrap()
}

#[test]
fn three_native_stages_retain_partial_bytes_and_four_parent_endpoint_ceiling() {
    let mut backend = Fixture::new();
    let expected: Vec<_> = backend.input.iter().copied().collect();
    let report = run(&plan(), &mut backend);
    assert_eq!(report.status, 0);
    assert_eq!(report.stages, [Some(0); 3]);
    assert_eq!(backend.output, expected);
    assert_eq!(backend.maximum, 4);
    assert_eq!(backend.opened, [(false, false), (true, true)]);
    backend.retired();
}

#[test]
fn pair_and_spawn_exhaustion_roll_back_every_boundary() {
    for boundary in 1..=4 {
        let mut backend = Fixture::new();
        backend.fail = Some(("pair", boundary));
        assert_eq!(run(&plan(), &mut backend).status, 2);
        backend.retired();
    }
    for position in 1..=3 {
        let mut backend = Fixture::new();
        backend.fail = Some(("spawn", position));
        let report = run(&plan(), &mut backend);
        assert_eq!(
            (report.status, report.failed_stage),
            (125, Some(position as u8))
        );
        backend.retired();
    }
}

#[test]
fn io_admission_count_and_lifecycle_errors_retire_every_resource() {
    for operation in [
        "open",
        "file_read",
        "read",
        "write",
        "output",
        "state",
        "close",
        "reap",
    ] {
        let maximum = match operation {
            "open" => 2,
            "close" => 4,
            "reap" => 3,
            _ => 1,
        };
        for position in 1..=maximum {
            let mut backend = Fixture::new();
            backend.fail = Some((operation, position));
            assert_eq!(run(&plan(), &mut backend).status, 2, "{operation}");
            backend.retired();
        }
    }
    for operation in [
        "file_read",
        "read",
        "write",
        "zero_write",
        "output",
        "zero_output",
    ] {
        let mut backend = Fixture::new();
        backend.invalid = Some(operation);
        assert_eq!(run(&plan(), &mut backend).status, 2, "{operation}");
        backend.retired();
    }
}

#[test]
fn parked_pipeline_cancellation_counts_only_two_waits_and_deadline_reclaims() {
    let hold = pipeline::parse(b"cat | cat | hold").unwrap();
    let mut backend = Fixture::new();
    backend.frozen = true;
    backend.interrupt = true;
    let report = run(&hold, &mut backend);
    assert_eq!((report.status, report.canceled_waits), (130, Some(2)));
    assert_eq!((backend.interrupts, backend.cancellations), (1, 2));
    backend.retired();
    let mut backend = Fixture::new();
    backend.frozen = true;
    assert_eq!(run(&plan(), &mut backend).status, 124);
    assert_eq!(backend.pauses, 4096);
    backend.retired();
}

#[test]
fn running_pipeline_interrupts_before_io_and_with_partial_output_without_hold() {
    for at in [0, 5, 15, 30] {
        let mut backend = Fixture::new();
        backend.interrupt_at = Some(at);
        let report = run(&plan(), &mut backend);
        assert_eq!(report.status, 130);
        assert_eq!(report.canceled_waits, Some(3));
        assert_eq!(backend.pauses, at);
        assert_eq!(backend.interrupts, 0, "no hold-only interruption hook");
        assert_eq!(report.stages, [Some(137); 3]);
        if at == 5 {
            assert!(backend.partial_at_interrupt);
        }
        backend.retired();
        // No interrupted work or completion may contaminate the next command.
        backend.interrupt_at = None;
        assert_eq!(run(&plan(), &mut backend).status, 0);
        backend.retired();
    }
}

#[test]
fn failed_control_poll_reclaims_all_children_files_and_streams() {
    for at in [1, 5, 15] {
        let mut backend = Fixture::new();
        backend.fail = Some(("poll_interrupt", at));
        assert_eq!(run(&plan(), &mut backend).status, 2);
        assert_eq!(backend.calls["poll_interrupt"], at);
        backend.retired();
    }
}

#[test]
fn unsupported_stage_counts_reject_before_any_resource_admission() {
    for count in [0, 4, 256, usize::MAX] {
        let mut request = plan();
        request.count = count;
        let mut backend = Fixture::new();
        assert_eq!(run(&request, &mut backend).status, 125);
        assert!(backend.calls.is_empty());
        backend.retired();
    }
}

#[test]
fn death_observation_is_one_shot_and_requires_both_neighbors_parked() {
    for (line, notifications) in [
        (b"cat | die | cat" as &[u8], 1),
        (b"cat | fault | cat", 1),
        (b"cat | die", 0),
        (b"cat | cat | cat", 0),
        (b"cat | die | hold", 0),
    ] {
        let mut backend = Fixture::new();
        backend.frozen = true;
        let request = pipeline::parse(line).unwrap();
        assert_eq!(run(&request, &mut backend).status, 124);
        assert_eq!(backend.peer_notifications, notifications);
        backend.retired();
    }
}

#[test]
fn resumable_jobs_interleave_without_losing_partial_output_or_yielding_in_step() {
    let mut first = Fixture::new();
    first.input.truncate(173);
    let expected_first: Vec<_> = first.input.iter().copied().collect();
    let mut second = Fixture::new();
    second.input = (0..219).map(|i| b'Z' - (i % 26) as u8).collect();
    let expected_second: Vec<_> = second.input.iter().copied().collect();
    let mut first = Job::start(&plan(), &mut first);
    let mut second = Job::start(&plan(), &mut second);
    let mut reports = [None; 2];
    let mut partial_output_turns = 0;
    for _ in 0..4096 {
        for (index, job) in [&mut first, &mut second].into_iter().enumerate() {
            if reports[index].is_some() {
                continue;
            }
            let calls = job.backend.calls.get("output").copied().unwrap_or(0);
            let bytes = job.backend.output.len();
            let pauses = job.backend.pauses;
            reports[index] = job.step();
            assert_eq!(job.backend.pauses, pauses, "step must return to its caller");
            let output_calls = job.backend.calls.get("output").copied().unwrap_or(0) - calls;
            assert!(
                output_calls <= 1,
                "one acknowledged output attempt per step"
            );
            if output_calls == 1 && job.backend.output.len() - bytes == 3 {
                partial_output_turns += 1;
            }
            if reports[index].is_none() {
                job.backend.pause();
            }
        }
        if reports.iter().all(Option::is_some) {
            break;
        }
    }
    assert!(
        partial_output_turns > 80,
        "exercise partial acknowledgements"
    );
    for report in reports {
        let report = report.expect("bounded interleaved completion");
        assert_eq!(report.status, 0);
        assert_eq!(report.stages, [Some(0); 3]);
    }
    assert_eq!(first.backend.output, expected_first);
    assert_eq!(second.backend.output, expected_second);
    first.backend.retired();
    second.backend.retired();
    for (index, job) in [&mut first, &mut second].into_iter().enumerate() {
        let calls = job.backend.calls.clone();
        let report = reports[index].unwrap();
        assert_eq!(job.interrupt(), report);
        assert_eq!(job.step(), Some(report));
        assert_eq!(job.backend.calls, calls);
        assert_eq!(job.backend.cancellations, 0);
    }
}

#[test]
fn explicit_interrupt_retires_full_pipe_without_another_scheduler_tick() {
    let mut backend = Fixture::new();
    backend.frozen = true;
    let mut job = Job::start(&plan(), &mut backend);
    for _ in 0..32 {
        assert!(job.step().is_none());
    }
    assert!(job.backend.pipes.iter().any(|pipe| pipe.len() == 32));
    assert_eq!(job.backend.pauses, 0);
    let report = job.interrupt();
    assert_eq!(report.status, 130);
    assert_eq!(report.canceled_waits, Some(3));
    assert_eq!(report.stages, [Some(137); 3]);
    assert_eq!(job.backend.pauses, 0);
    job.backend.retired();
    let calls = job.backend.calls.clone();
    let cancellations = job.backend.cancellations;
    for _ in 0..3 {
        assert_eq!(job.step(), Some(report));
        assert_eq!(job.interrupt(), report);
    }
    assert_eq!(job.backend.calls, calls);
    assert_eq!(job.backend.cancellations, cancellations);
}

#[test]
fn dropping_resumable_jobs_reclaims_full_pipes_and_partially_acknowledged_output() {
    for partial_output in [false, true] {
        let mut backend = Fixture::new();
        backend.frozen = !partial_output;
        {
            let mut job = Job::start(&plan(), &mut backend);
            if partial_output {
                for _ in 0..512 {
                    assert!(job.step().is_none());
                    if !job.backend.output.is_empty() {
                        break;
                    }
                    job.backend.pause();
                }
                assert_eq!(job.backend.output.len(), 3);
            } else {
                for _ in 0..32 {
                    assert!(job.step().is_none());
                }
                assert!(job.backend.pipes.iter().any(|pipe| pipe.len() == 32));
            }
        }
        backend.retired();
        assert_eq!(backend.calls["reap"], 3);
    }
}

#[test]
fn resumable_deadline_is_cumulative_and_completion_controls_are_immutable() {
    let mut backend = Fixture::new();
    backend.frozen = true;
    let mut job = Job::start(&plan(), &mut backend);
    for _ in 0..4096 {
        assert!(job.step().is_none());
    }
    assert_eq!(job.backend.calls["poll_interrupt"], 4096);
    assert_eq!(job.backend.pauses, 0);
    let report = job
        .step()
        .expect("deadline after exactly the admitted turns");
    assert_eq!(report.status, 124);
    job.backend.retired();
    let calls = job.backend.calls.clone();
    for _ in 0..3 {
        assert_eq!(job.step(), Some(report));
        assert_eq!(job.interrupt(), report);
    }
    assert_eq!(job.backend.calls, calls);
    assert_eq!(job.backend.cancellations, 0);
}

#[test]
fn resumable_start_failure_is_clean_before_any_step_and_cannot_be_interrupted() {
    let mut backend = Fixture::new();
    backend.fail = Some(("spawn", 2));
    let mut job = Job::start(&plan(), &mut backend);
    job.backend.retired();
    assert_eq!(job.backend.pauses, 0);
    assert!(!job.backend.calls.contains_key("poll_interrupt"));
    let calls = job.backend.calls.clone();
    let report = job.step().expect("failed admission is already terminal");
    assert_eq!((report.status, report.failed_stage), (125, Some(2)));
    assert_eq!(job.interrupt(), report);
    assert_eq!(job.backend.calls, calls);
    assert_eq!(job.backend.cancellations, 0);
}

#[test]
fn interrupt_and_output_errors_discard_only_unacknowledged_partial_output() {
    for failure in [
        None,
        Some("output"),
        Some("zero_output"),
        Some("failed_output"),
    ] {
        let mut backend = Fixture::new();
        let expected: Vec<_> = backend.input.iter().copied().take(3).collect();
        {
            let mut job = Job::start(&plan(), &mut backend);
            for _ in 0..512 {
                assert!(job.step().is_none());
                if !job.backend.output.is_empty() {
                    break;
                }
                job.backend.pause();
            }
            assert_eq!(job.backend.output, expected);
            let pauses = job.backend.pauses;
            let output_calls = job.backend.calls["output"];
            let report = if let Some(failure) = failure {
                if failure == "failed_output" {
                    job.backend.fail = Some(("output", output_calls + 1));
                } else {
                    job.backend.invalid = Some(failure);
                }
                let report = job
                    .step()
                    .expect("partial acknowledgement failure retires job");
                assert_eq!(report.status, 2);
                assert_eq!(job.backend.calls["output"], output_calls + 1);
                report
            } else {
                let report = job.interrupt();
                assert_eq!(report.status, 130);
                assert_eq!(report.canceled_waits, Some(3));
                assert_eq!(job.backend.calls["output"], output_calls);
                report
            };
            assert_eq!(job.backend.pauses, pauses);
            assert_eq!(job.backend.output, expected);
            job.backend.retired();
            let calls = job.backend.calls.clone();
            assert_eq!(job.step(), Some(report));
            assert_eq!(job.interrupt(), report);
            assert_eq!(job.backend.calls, calls);
        }
        backend.retired();
        assert_eq!(
            backend.output, expected,
            "drop cannot emit an unacknowledged suffix"
        );
    }
}

#[test]
fn background_ignores_the_foreground_latch_and_preserves_output_until_collected() {
    let mut backend = Fixture::new();
    let expected: Vec<_> = backend.input.iter().copied().collect();
    let mut slot = Background::new(&mut backend);
    let id = slot.launch(&plan()).unwrap();
    assert_eq!(slot.status(), Some((id, None)));
    assert_eq!(slot.launch(&plan()), Err(LaunchError::Busy));
    assert_eq!(slot.collect(id + 1, true), None);
    while slot.advance() {
        slot.job.backend.pause();
    }
    assert_eq!(slot.job.backend.calls.get("poll_interrupt"), None);
    assert_eq!(slot.job.backend.output, expected);
    slot.job.backend.retired();
    let report = slot.status().unwrap().1.unwrap();
    assert_eq!(report.status, 0);
    assert_eq!(slot.launch(&plan()), Err(LaunchError::Busy));
    assert_eq!(slot.collect(id, true), Some(report));
    assert_eq!(slot.status(), None);
    assert!(!slot.advance());
}

#[test]
fn background_cancel_reuse_and_foreground_interrupt_retire_only_selected_handles() {
    let mut backend = Fixture::new();
    let mut slot = Background::new(&mut backend);
    let id = slot.launch(&plan()).unwrap();
    assert!(slot.advance());
    assert_eq!(slot.collect(id, true).unwrap().status, 130);
    slot.job.backend.retired();
    let next = slot.launch(&plan()).unwrap();
    assert!(next > id);
    assert_eq!(slot.collect(id, true), None);
    slot.job.backend.interrupt_at = Some(0);
    assert!(slot.advance());
    assert_eq!(slot.collect(next, false).unwrap().status, 130);
    slot.job.backend.retired();
    assert_eq!(slot.collect(next, false), None);
    slot.job.backend.interrupt_at = None;
    slot.job.backend.input = b"fresh".iter().copied().collect();
    let third = slot.launch(&plan()).unwrap();
    assert_eq!(slot.collect(third, false).unwrap().status, 0);
    assert_eq!(slot.job.backend.output, b"fresh");
    slot.job.backend.retired();
}

#[test]
fn background_rejects_console_output_exhaustion_and_partial_launch_without_a_record() {
    let mut backend = Fixture::new();
    let mut slot = Background::new(&mut backend);
    assert_eq!(
        slot.launch(&pipeline::parse(b"cat | slow").unwrap()),
        Err(LaunchError::RedirectRequired)
    );
    assert!(slot.job.backend.calls.is_empty());
    slot.job.backend.fail = Some(("spawn", 2));
    assert!(matches!(
        slot.launch(&plan()),
        Err(LaunchError::Failed(Report {
            failed_stage: Some(2),
            ..
        }))
    ));
    assert_eq!(slot.status(), None);
    slot.job.backend.retired();
    slot.last_id = u64::MAX;
    let before = slot.job.backend.calls.clone();
    assert_eq!(slot.launch(&plan()), Err(LaunchError::Exhausted));
    assert_eq!(slot.job.backend.calls, before);
}

#[test]
fn partial_delegation_failure_reclaims_the_entire_group_before_reuse() {
    for position in 1..=3 {
        let mut backend = Fixture::new();
        backend.fail = Some(("delegate", position));
        let mut slot = Background::new(&mut backend);
        let id = slot.launch(&plan()).unwrap();
        assert!(slot.advance());
        assert!(!slot.job.backend.calls.contains_key("delegate"));
        assert_eq!(slot.collect(id, false).unwrap().status, 2);
        assert_eq!(slot.job.backend.calls["delegate"], position);
        slot.job.backend.retired();
        let next = slot.launch(&plan()).unwrap();
        assert_eq!(slot.collect(next, false).unwrap().status, 0);
        assert_eq!(slot.job.backend.calls["delegate"], position + 3);
        slot.job.backend.retired();
    }
}

#[test]
fn two_records_keep_independent_progress_and_never_alias_after_collection() {
    let mut backends = [Fixture::new(), Fixture::new()];
    let mut table = Table::new(&mut backends);
    let cmd = pipeline::parse(b"gen | cat | hold > /TMP/O").unwrap();
    for cycle in 0..32 {
        let a = table.launch(&cmd).unwrap();
        let b = table.launch(&cmd).unwrap();
        assert_eq!((a, b), (cycle * 2 + 1, cycle * 2 + 2));
        assert_eq!(table.launch(&cmd), Err(LaunchError::Busy));
        assert!(!table.fits(&cmd));
        assert_eq!(table.id_at(0), Some(a));
        assert_eq!(table.id_at(1), Some(b));
        assert_eq!(table.id_at(2), None);
        assert!(table.advance());
        assert_eq!(table.collect(a - 1, true), None);
        let turns = table.slots[0].job.turns;
        let backend = &mut table.slots[1].job.backend;
        backend.interrupt_at = Some(backend.pauses + 1);
        assert_eq!(table.collect(b, false).unwrap().status, 130);
        assert_eq!(table.slots[0].job.turns, turns - 1);
        assert_eq!(table.slots[0].status(), Some((a, None)));
        assert_eq!(table.collect(b, true), None);
        assert!(table.fits(&cmd));
        assert_eq!(table.id_at(1), None);
        assert_eq!(table.collect(a, true).unwrap().status, 130);
        for slot in &table.slots {
            slot.job.backend.retired();
            assert_eq!(slot.job.backend.maximum, 3);
        }
    }
    table.last_id = u64::MAX;
    assert_eq!(table.launch(&cmd), Err(LaunchError::Exhausted));
}

#[test]
fn retained_input_denies_overcommit_before_truncation_and_drop_cleans_both_slots() {
    let mut backends = [Fixture::new(), Fixture::new()];
    {
        let mut table = Table::new(&mut backends);
        let first = table.launch(&plan()).unwrap();
        let cmd = pipeline::parse(b"gen | cat > /TMP/O").unwrap();
        assert_eq!(table.launch(&cmd), Err(LaunchError::Exhausted));
        assert!(table.slots[1].job.backend.calls.is_empty());
        assert_eq!(table.collect(first, true).unwrap().status, 130);
        assert_eq!(table.launch(&cmd), Ok(2));
        assert_eq!(table.launch(&plan()), Err(LaunchError::Exhausted));
        assert_eq!(table.launch(&cmd), Ok(3));
    }
    for backend in &backends {
        backend.retired();
    }
}

#[test]
fn paused_wait_keeps_handles_and_budget_peer_advances_and_fg_resumes() {
    let mut backends = [Fixture::new(), Fixture::new()];
    let mut table = Table::new(&mut backends);
    let cmd = pipeline::parse(b"gen | cat | hold > /TMP/O").unwrap();
    let a = table.launch(&cmd).unwrap();
    let b = table.launch(&cmd).unwrap();
    assert!(!table.suspend(0, true));
    assert!(table.suspend(a, true));
    assert!(table.suspend(a, true));
    assert_eq!(table.wait_for(a, 1001), Err(Error::Failed));
    assert_eq!(table.wait_for(a, 0), Ok(None));
    assert_eq!(table.wait_for(a, 1000), Ok(None));
    assert_eq!(table.slots[0].job.turns, 4096);
    assert_eq!(table.slots[1].job.turns, 4096 - 1002);
    let backend = &mut table.slots[0].job.backend;
    assert_eq!(backend.calls["suspend"], 3);
    assert_eq!(backend.pauses, 1000);
    backend.interrupt_at = Some(1000);
    assert_eq!(table.collect(a, false).unwrap().status, 130);
    assert_eq!(table.slots[0].job.backend.calls["resume"], 3);
    assert!(table.suspend(b, true));
    assert_eq!(table.collect(b, true).unwrap().status, 130);
    assert_eq!(table.wait_for(b, 0), Err(Error::Failed));
    let c = table.launch(&plan()).unwrap();
    assert_eq!(table.wait_for(c, 1000).unwrap().unwrap().status, 0);
    assert_eq!(table.collect(c, true), None);
    for slot in &table.slots {
        slot.job.backend.retired();
    }
}

#[test]
fn failed_partial_pause_or_resume_retains_one_error_report_without_live_children() {
    for op in ["suspend", "resume"] {
        for position in 1..=3 {
            let mut backends = [Fixture::new(), Fixture::new()];
            backends[0].fail = Some((op, position));
            let mut table = Table::new(&mut backends);
            let id = table.launch(&plan()).unwrap();
            if op == "resume" {
                assert!(table.suspend(id, true));
            }
            assert!(!table.suspend(id, op == "suspend"));
            table.slots[0].job.backend.retired();
            assert_eq!(table.wait_for(id, 0).unwrap().unwrap().status, 2);
            assert!(table.records().next().is_none());
        }
    }
}
