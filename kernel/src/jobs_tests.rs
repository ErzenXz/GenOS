use super::*;
use crate::{
    pipeline::{Progress, StageIo},
    stream::StreamError,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    vec::Vec,
};

#[derive(Default)]
struct Counts {
    starts: Cell<usize>,
    polls: Cell<usize>,
    stops: Cell<usize>,
    written: Cell<usize>,
    blocked: Cell<usize>,
}

enum Behavior {
    Stuck,
    Writer,
    Exit(u8),
}

struct Task {
    counts: Rc<Counts>,
    behavior: Behavior,
    fail_start: bool,
}

impl Stage for Task {
    fn start(&mut self) -> Result<(), u8> {
        self.counts.starts.set(self.counts.starts.get() + 1);
        if self.fail_start {
            Err(9)
        } else {
            Ok(())
        }
    }
    fn poll(&mut self, io: &mut StageIo<'_>) -> Progress {
        self.counts.polls.set(self.counts.polls.get() + 1);
        match self.behavior {
            Behavior::Stuck => Progress::Pending,
            Behavior::Exit(status) => Progress::Exit(status),
            Behavior::Writer => match io.write(&[7; 128]) {
                Ok(n) => {
                    self.counts.written.set(self.counts.written.get() + n);
                    Progress::Pending
                }
                Err(StreamError::WouldBlock) => {
                    self.counts.blocked.set(self.counts.blocked.get() + 1);
                    Progress::Pending
                }
                Err(StreamError::BrokenPeer) => Progress::Exit(141),
                result => panic!("unexpected write {result:?}"),
            },
        }
    }
    fn stop(&mut self) {
        self.counts.stops.set(self.counts.stops.get() + 1);
    }
}

fn tasks() -> [Task; 2] {
    core::array::from_fn(|i| Task {
        counts: Rc::new(Counts::default()),
        behavior: if i == 0 {
            Behavior::Writer
        } else {
            Behavior::Stuck
        },
        fail_start: false,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Mode {
    raw: bool,
    echo: bool,
}
const SHELL: Mode = Mode {
    raw: false,
    echo: true,
};
const RAW: Mode = Mode {
    raw: true,
    echo: false,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Mode(Mode),
    Owner(Option<JobId>),
}

struct ConsoleState {
    owner: Option<JobId>,
    mode: Mode,
    restores: usize,
    actions: Vec<Action>,
}
#[derive(Clone)]
struct Console(Rc<RefCell<ConsoleState>>);
impl Terminal for Console {
    type Mode = Mode;
    fn mode(&self) -> Mode {
        self.0.borrow().mode
    }
    fn set_mode(&mut self, mode: Mode) {
        let mut state = self.0.borrow_mut();
        state.mode = mode;
        state.actions.push(Action::Mode(mode));
        if mode == SHELL {
            state.restores += 1;
        }
    }
    fn set_owner(&mut self, owner: Option<JobId>) {
        let mut state = self.0.borrow_mut();
        state.owner = owner;
        state.actions.push(Action::Owner(owner));
    }
}
type Table<const J: usize = 2> = JobTable<Task, 2, J, Console>;
fn table<const J: usize>() -> Table<J> {
    Table::new(Console(Rc::new(RefCell::new(ConsoleState {
        owner: None,
        mode: SHELL,
        restores: 0,
        actions: Vec::new(),
    }))))
    .unwrap()
}
fn prompt_available(table: &Table) {
    assert_eq!(table.foreground(), None);
    let terminal = table.terminal().0.borrow();
    assert_eq!(terminal.owner, None);
    assert_eq!(terminal.mode, SHELL);
}

#[test]
fn every_shell_mode_snapshot_restores_after_revoking_input() {
    for raw in [false, true] {
        for echo in [false, true] {
            for finish in 0..4 {
                let mut table = table::<2>();
                let terminal = table.terminal().clone();
                let shell_mode = Mode { raw, echo };
                terminal.0.borrow_mut().mode = shell_mode;
                let mut stages = tasks();
                if finish == 0 {
                    stages[0].behavior = Behavior::Exit(0);
                    stages[1].behavior = Behavior::Exit(0);
                }
                let id = table.launch(stages, true).unwrap();
                table
                    .set_mode(
                        id,
                        0,
                        Mode {
                            raw: !raw,
                            echo: !echo,
                        },
                    )
                    .unwrap();
                match finish {
                    0 => table.step(),
                    1 => table.bg(id).unwrap(),
                    2 => table.kill(id).unwrap(),
                    _ => {
                        drop(table);
                    }
                }
                let state = terminal.0.borrow();
                assert_eq!(state.owner, None);
                assert_eq!(state.mode, shell_mode);
                assert_eq!(
                    &state.actions[state.actions.len() - 2..],
                    &[Action::Owner(None), Action::Mode(shell_mode),]
                );
            }
        }
    }
}

#[test]
fn ctrl_c_stops_full_pipeline_without_polling_and_preserves_background_job() {
    let mut table = table::<2>();
    let stages = tasks();
    let counts = stages.each_ref().map(|t| t.counts.clone());
    let foreground = table.launch(stages, true).unwrap();
    let background = table.launch(tasks(), false).unwrap();
    table.set_mode(foreground, 0, RAW).unwrap();
    table.step();
    table.step();
    assert_eq!(counts[0].written.get(), 32);
    assert_eq!(counts[0].blocked.get(), 1);
    let polls = counts.each_ref().map(|c| c.polls.get());
    assert_eq!(table.interrupt(), Some(foreground));
    prompt_available(&table);
    assert_eq!(table.interrupt(), None);
    assert_eq!(counts.each_ref().map(|c| c.polls.get()), polls);
    assert!(counts.iter().all(|c| c.stops.get() == 1));
    assert_eq!(table.jobs()[0].unwrap().status, Some(130));
    assert_eq!(table.jobs()[1].unwrap().status, None);
    table.step();
    assert_eq!(counts.each_ref().map(|c| c.polls.get()), polls);
    assert_eq!(table.reap(foreground), Ok(130));
    // The same controller accepts a subsequent foreground operation immediately.
    table.fg(background).unwrap();
    table.kill(background).unwrap();
    prompt_available(&table);
    assert_eq!(table.reap(background), Ok(137));
}

#[test]
fn fg_bg_restore_exact_modes_and_deny_background_changes() {
    let mut table = table::<2>();
    let a = table.launch(tasks(), true).unwrap();
    let b = table.launch(tasks(), false).unwrap();
    table.set_mode(a, 0, RAW).unwrap();
    assert_eq!(table.set_mode(b, 0, SHELL), Err(JobError::NotForeground));
    assert_eq!(table.fg(b), Err(JobError::ForegroundBusy));
    table.fg(a).unwrap(); // repeated fg must not overwrite the saved shell mode
    table.bg(b).unwrap(); // does not detach a different foreground job
    assert_eq!(table.foreground(), Some(a));
    table.bg(a).unwrap();
    prompt_available(&table);
    table.fg(a).unwrap();
    assert_eq!(table.terminal().mode(), RAW);
    table.bg(a).unwrap();
    table.fg(b).unwrap();
    assert_eq!(table.terminal().mode(), SHELL);
    table.kill(a).unwrap(); // background kill must leave b's ownership intact
    assert_eq!(table.foreground(), Some(b));
    table.set_mode(b, 0, RAW).unwrap();
    table.kill(b).unwrap();
    prompt_available(&table);
}

#[test]
fn normal_exit_and_peer_death_restore_mode_with_last_stage_status() {
    for status in [0, 7, 137] {
        let mut table = table::<2>();
        let mut stages = tasks();
        // Reader death closes its end; producer observes BrokenPeer next step.
        stages[1].behavior = Behavior::Exit(status);
        let counts = stages.each_ref().map(|t| t.counts.clone());
        let id = table.launch(stages, true).unwrap();
        table.set_mode(id, 0, RAW).unwrap();
        for _ in 0..3 {
            table.step();
        }
        prompt_available(&table);
        assert!(counts.iter().all(|c| c.stops.get() == 1));
        assert_eq!(table.kill(id), Err(JobError::Finished));
        assert_eq!(table.fg(id), Err(JobError::Finished));
        assert_eq!(table.bg(id), Err(JobError::Finished));
        assert_eq!(
            table.set_mode(id, 0, RAW),
            Err(JobError::Stage(StageTerminationError::AlreadyFinished))
        );
        assert_eq!(table.reap(id), Ok(status));
        assert_eq!(table.reap(id), Err(JobError::UnknownJob));
    }
}

#[test]
fn record_exhaustion_reaping_and_stale_ids_do_not_start_or_target_new_jobs() {
    let mut table = table::<2>();
    let a = table.launch(tasks(), false).unwrap();
    let b = table.launch(tasks(), false).unwrap();
    assert_eq!(table.reap(a), Err(JobError::StillRunning));
    table.kill(a).unwrap();
    let rejected = tasks();
    let counts = rejected.each_ref().map(|t| t.counts.clone());
    assert_eq!(table.launch(rejected, true), Err(JobError::Full));
    assert!(counts
        .iter()
        .all(|c| c.starts.get() == 0 && c.stops.get() == 0));
    assert_eq!(table.reap(a), Ok(137));
    let c = table.launch(tasks(), true).unwrap();
    assert!(c.value() > b.value());
    assert_eq!(table.kill(a), Err(JobError::UnknownJob));
    assert_eq!(table.fg(a), Err(JobError::UnknownJob));
    assert_eq!(table.bg(a), Err(JobError::UnknownJob));
    assert_eq!(table.set_mode(a, 0, RAW), Err(JobError::UnknownJob));
    assert_eq!(table.foreground(), Some(c));
    assert_eq!(table.jobs()[1].unwrap().id, b);
}

#[test]
fn failed_launch_rolls_back_every_attempted_stage_and_keeps_terminal() {
    for failed in 0..2 {
        let mut table = table::<2>();
        let mut stages = tasks();
        stages[failed].fail_start = true;
        let counts = stages.each_ref().map(|t| t.counts.clone());
        assert_eq!(
            table.launch(stages, true),
            Err(JobError::Pipeline(PipelineError::Start {
                stage: failed,
                status: 9
            }))
        );
        assert_eq!(table.jobs(), [None; 2]);
        prompt_available(&table);
        for (i, c) in counts.iter().enumerate() {
            assert_eq!(c.starts.get(), usize::from(i <= failed));
            assert_eq!(c.stops.get(), usize::from(i <= failed));
        }
        assert_eq!(table.launch(tasks(), true).unwrap().value(), 1);
        let rejected = tasks();
        let counts = rejected.each_ref().map(|t| t.counts.clone());
        assert_eq!(table.launch(rejected, true), Err(JobError::ForegroundBusy));
        assert!(counts.iter().all(|c| c.starts.get() == 0));
    }
}

#[test]
fn identifier_exhaustion_never_wraps_or_starts_rejected_work() {
    let mut table = table::<2>();
    table.next_id = Some(u64::MAX);
    let id = table.launch(tasks(), false).unwrap();
    assert_eq!(id.value(), u64::MAX);
    table.kill(id).unwrap();
    table.reap(id).unwrap();
    let rejected = tasks();
    let counts = rejected.each_ref().map(|t| t.counts.clone());
    assert_eq!(table.launch(rejected, true), Err(JobError::IdExhausted));
    assert!(counts.iter().all(|c| c.starts.get() == 0));
    prompt_available(&table);
}

#[test]
fn drop_stops_live_jobs_once_and_restores_shell_after_mode_change() {
    for _ in 0..32 {
        let mut table = table::<2>();
        let terminal = table.terminal().clone();
        let a = tasks();
        let b = tasks();
        let counts = [
            a.each_ref().map(|t| t.counts.clone()),
            b.each_ref().map(|t| t.counts.clone()),
        ];
        let id = table.launch(a, true).unwrap();
        table.launch(b, false).unwrap();
        table.set_mode(id, 0, RAW).unwrap();
        table.step();
        table.step();
        drop(table);
        assert!(counts.iter().flatten().all(|c| c.stops.get() == 1));
        assert_eq!(terminal.mode(), SHELL);
        assert_eq!(terminal.0.borrow().owner, None);
        assert_eq!(terminal.0.borrow().restores, 2); // initial fg mode, then Drop
    }
}

#[test]
fn invalid_job_and_stage_budgets_fail_admission() {
    let console = table::<2>().terminal().clone();
    assert!(matches!(
        Table::<0>::new(console.clone()),
        Err(JobError::InvalidCapacity)
    ));
    assert!(matches!(
        Table::<5>::new(console.clone()),
        Err(JobError::InvalidCapacity)
    ));
    assert!(matches!(
        JobTable::<Task, 0, 1, _>::new(console.clone()),
        Err(JobError::InvalidCapacity)
    ));
    assert!(matches!(
        JobTable::<Task, 5, 1, _>::new(console),
        Err(JobError::InvalidCapacity)
    ));
}

#[test]
fn mode_changer_exit_restores_baseline_while_siblings_remain_pending() {
    for owner in 0..2 {
        for raw in [false, true] {
            for echo in [false, true] {
                let mut table = table::<2>();
                let baseline = Mode { raw, echo };
                table.terminal().0.borrow_mut().mode = baseline;
                let mut stages = tasks();
                for (i, stage) in stages.iter_mut().enumerate() {
                    stage.behavior = if i == owner {
                        Behavior::Exit(7)
                    } else {
                        Behavior::Stuck
                    };
                }
                let counts = stages.each_ref().map(|t| t.counts.clone());
                let id = table.launch(stages, true).unwrap();
                table.set_mode(id, owner, RAW).unwrap();
                table.step();
                assert_eq!(table.terminal().mode(), baseline);
                assert_eq!(table.foreground(), Some(id));
                assert_eq!(table.terminal().0.borrow().owner, Some(id));
                assert_eq!(table.jobs()[0].unwrap().status, None);
                assert_eq!(counts[owner].stops.get(), 1);
                assert_eq!(counts[1 - owner].stops.get(), 0);
                assert_eq!(
                    table.set_mode(id, owner, RAW),
                    Err(JobError::Stage(StageTerminationError::AlreadyFinished))
                );
                let actions = table.terminal().0.borrow().actions.len();
                table.step();
                assert_eq!(table.terminal().0.borrow().actions.len(), actions);
                assert_eq!(table.interrupt(), Some(id));
                assert_eq!(table.terminal().mode(), baseline);
                assert_eq!(table.reap(id), Ok(130));
                assert!(counts.iter().all(|c| c.stops.get() == 1));
            }
        }
    }
}

#[test]
fn mode_changer_death_with_full_pipe_restores_without_another_poll() {
    for _ in 0..32 {
        let mut table = table::<2>();
        let terminal = table.terminal().clone();
        let stages = tasks();
        let counts = stages.each_ref().map(|t| t.counts.clone());
        let id = table.launch(stages, true).unwrap();
        table.set_mode(id, 0, RAW).unwrap();
        table.step();
        table.step();
        assert_eq!(counts[0].written.get(), 32);
        assert_eq!(counts[0].blocked.get(), 1);
        let polls = counts.each_ref().map(|c| c.polls.get());
        let actions = table.terminal().0.borrow().actions.len();
        assert_eq!(
            table.set_mode(id, usize::MAX, SHELL),
            Err(JobError::Stage(StageTerminationError::InvalidStage))
        );
        assert_eq!(
            table.terminate_stage(id, 2, 137),
            Err(JobError::Stage(StageTerminationError::InvalidStage))
        );
        assert_eq!(table.terminal().mode(), RAW);
        assert_eq!(table.terminal().0.borrow().actions.len(), actions);
        assert_eq!(table.records[0].as_ref().unwrap().mode_owner, Some(0));
        table.terminate_stage(id, 0, 137).unwrap();
        assert_eq!(counts.each_ref().map(|c| c.polls.get()), polls);
        assert_eq!(table.terminal().mode(), SHELL);
        assert_eq!(table.foreground(), Some(id));
        assert_eq!(counts[0].stops.get(), 1);
        assert_eq!(counts[1].stops.get(), 0);
        assert_eq!(
            table.terminate_stage(id, 0, 0),
            Err(JobError::Stage(StageTerminationError::AlreadyFinished))
        );
        assert_eq!(
            table.set_mode(id, usize::MAX, RAW),
            Err(JobError::Stage(StageTerminationError::InvalidStage))
        );
        table.terminate_stage(id, 1, 9).unwrap();
        prompt_available(&table);
        assert_eq!(table.reap(id), Ok(9));
        let replacement = table.launch(tasks(), true).unwrap();
        table.set_mode(replacement, 1, RAW).unwrap();
        assert_eq!(table.terminate_stage(id, 1, 0), Err(JobError::UnknownJob));
        assert_eq!(table.terminal().mode(), RAW);
        drop(table);
        assert_eq!(terminal.mode(), SHELL);
        assert!(counts.iter().all(|c| c.stops.get() == 1));
    }
}

#[test]
fn previous_changer_death_cannot_reset_a_live_changers_mode() {
    let mut table = table::<2>();
    let mut stages = tasks();
    stages[0].behavior = Behavior::Exit(0);
    let id = table.launch(stages, true).unwrap();
    table.set_mode(id, 0, SHELL).unwrap();
    table.set_mode(id, 1, RAW).unwrap();
    table.step();
    assert_eq!(table.terminal().mode(), RAW);
    table.terminate_stage(id, 1, 137).unwrap();
    prompt_available(&table);
    assert_eq!(table.reap(id), Ok(137));
}

#[test]
fn background_mode_owner_death_discards_saved_mode_without_touching_foreground() {
    // Both normal stage exit and explicit death discard a background snapshot.
    for natural in [false, true] {
        let mut table = table::<2>();
        let mut stages = tasks();
        stages[0].behavior = if natural {
            Behavior::Exit(0)
        } else {
            Behavior::Stuck
        };
        let background = table.launch(stages, true).unwrap();
        table.set_mode(background, 0, RAW).unwrap();
        table.bg(background).unwrap();
        let foreground = table.launch(tasks(), true).unwrap();
        let different = Mode {
            raw: true,
            echo: true,
        };
        table.set_mode(foreground, 1, different).unwrap();
        if natural {
            table.step();
        } else {
            table.terminate_stage(background, 0, 137).unwrap();
        }
        assert_eq!(table.foreground(), Some(foreground));
        assert_eq!(table.terminal().mode(), different);
        table.bg(foreground).unwrap();
        table.fg(background).unwrap();
        assert_eq!(table.terminal().mode(), SHELL);
        table.set_mode(background, 1, RAW).unwrap();
        table.bg(background).unwrap();
        table.fg(foreground).unwrap();
        table.terminate_stage(background, 1, 0).unwrap();
        assert_eq!(table.jobs()[0].unwrap().status, Some(0));
        assert_eq!(table.terminal().mode(), different);
        assert_eq!(table.foreground(), Some(foreground));
        table.kill(foreground).unwrap();
        prompt_available(&table);
    }
}

#[test]
fn unmodified_job_uses_current_shell_mode_on_each_foreground_acquisition() {
    let mut table = table::<2>();
    let id = table.launch(tasks(), true).unwrap();
    table.bg(id).unwrap();
    // A shell setting changed between foreground sessions is the new baseline.
    table.terminal().0.borrow_mut().mode = RAW;
    table.fg(id).unwrap();
    assert_eq!(table.terminal().mode(), RAW);
    table.set_mode(id, 0, SHELL).unwrap();
    table.terminate_stage(id, 0, 137).unwrap();
    assert_eq!(table.terminal().mode(), RAW);
    table.kill(id).unwrap();
    assert_eq!(table.terminal().mode(), RAW);
}

#[test]
fn supported_capacity_boundaries_retire_mixed_finished_and_live_jobs_once() {
    fn exercise<const N: usize, const J: usize>() {
        let console = table::<2>().terminal().clone();
        let mut table = JobTable::<Task, N, J, _>::new(console.clone()).unwrap();
        let mut counts = Vec::new();
        for job in 0..J {
            let stages = core::array::from_fn(|_| Task {
                counts: Rc::new(Counts::default()),
                behavior: Behavior::Stuck,
                fail_start: false,
            });
            counts.extend(stages.iter().map(|t| t.counts.clone()));
            let id = table.launch(stages, job == J - 1).unwrap();
            if job == 0 && J > 1 {
                table.kill(id).unwrap(); // retained completed records count too
            }
            if job == J - 1 {
                table.set_mode(id, N - 1, RAW).unwrap();
            }
        }
        assert!(table.jobs().iter().all(Option::is_some));
        let rejected = core::array::from_fn(|_| Task {
            counts: Rc::new(Counts::default()),
            behavior: Behavior::Stuck,
            fail_start: false,
        });
        let rejected_counts = rejected.each_ref().map(|t| t.counts.clone());
        assert_eq!(table.launch(rejected, false), Err(JobError::Full));
        assert!(rejected_counts.iter().all(|c| c.starts.get() == 0));
        table.step();
        drop(table);
        assert!(counts
            .iter()
            .all(|c| c.starts.get() == 1 && c.stops.get() == 1));
        assert_eq!(console.mode(), SHELL);
        assert_eq!(console.0.borrow().owner, None);
    }
    exercise::<1, 1>();
    exercise::<1, 4>();
    exercise::<4, 1>();
    exercise::<4, 4>();
}
