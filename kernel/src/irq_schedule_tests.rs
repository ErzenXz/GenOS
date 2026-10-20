//! Seed-addressable composition of the production BSP scope, input and clock
//! policies. Delivery below is a host scheduling boundary, not an emulated CPU:
//! actual IF/entry/IRET behavior remains covered by the IRQ QEMU fixtures.

use crate::execution_state::{ExecutionState, Rejected, Scope};
use crate::input::{InputEvent, KeyEvent, EVENT_QUEUE_CAP};
use crate::input_state::InputState;
use crate::scoped_cell::{Busy, ScopedCell};
use crate::tick_clock::{Clock, FALLBACK_POLL_PERIOD};
use std::collections::VecDeque;
use std::vec::Vec;

const SEEDS: [u64; 8] = [1, 2, 3, 17, 64, 255, 0xf64, u64::MAX];
const STEPS: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Delay,
    Deliver,
    Unmasked,
    Nested,
    Borrowed,
    Saturate,
    Drain,
    Poll,
}

fn schedule(mut seed: u64) -> Vec<Event> {
    assert_ne!(seed, 0, "zero xorshift seed");
    let events = [
        Event::Delay,
        Event::Deliver,
        Event::Unmasked,
        Event::Nested,
        Event::Borrowed,
        Event::Saturate,
        Event::Drain,
        Event::Poll,
    ];
    // Every seed includes all failure classes; the remaining composition varies.
    let mut result = events.to_vec();
    for _ in result.len()..STEPS {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        result.push(events[(seed & 7) as usize]);
    }
    result
}

#[derive(Debug, Eq, PartialEq)]
struct Snapshot {
    ticks: u64,
    depth: usize,
    dropped: u64,
    pending: usize,
}

struct Campaign {
    scopes: ExecutionState,
    input: ScopedCell<InputState>,
    clock: ScopedCell<Clock>,
    expected: VecDeque<u8>,
    dropped: u64,
    ticks: u64,
    pending: usize,
}

impl Campaign {
    fn new() -> Self {
        Self {
            scopes: ExecutionState::new(),
            input: ScopedCell::new(InputState::new()),
            clock: ScopedCell::new(Clock::new()),
            expected: VecDeque::new(),
            dropped: 0,
            ticks: 0,
            pending: 0,
        }
    }

    fn accepted(&mut self, key: u8) {
        if self.expected.len() == EVENT_QUEUE_CAP {
            self.expected.pop_front();
            self.dropped += 1;
        }
        self.expected.push_back(key);
    }

    fn deliver(&mut self) {
        // Delay is bounded by the schedule length. Each later delivery is one
        // timer update and one bounded keyboard-byte decode, as in the adapters.
        let (scan, key) = if self.ticks & 1 == 0 {
            (0x1e, b'a')
        } else {
            (0x30, b'b')
        };
        self.scopes
            .try_irq(true, || {
                self.scopes
                    .try_with(Scope::Input, true, || {
                        self.input.try_with(|input| input.accept_byte(1, scan))
                    })
                    .unwrap()
                    .unwrap();
                self.scopes
                    .try_with(Scope::Clock, true, || {
                        self.clock.try_with(Clock::hardware_tick)
                    })
                    .unwrap()
                    .unwrap();
            })
            .unwrap();
        self.ticks += 1;
        self.accepted(key);
    }

    fn drain(&mut self) {
        self.scopes
            .try_with(Scope::Input, true, || {
                self.input
                    .try_with(|input| {
                        while let Some(key) = self.expected.pop_front() {
                            assert_eq!(input.pop(), Some(InputEvent::Key(KeyEvent::Char(key))));
                        }
                        assert_eq!(input.pop(), None);
                    })
                    .unwrap();
            })
            .unwrap();
    }

    fn step(&mut self, event: Event) {
        match event {
            Event::Delay => self.pending += 1,
            Event::Deliver => {
                self.deliver();
                while self.pending != 0 {
                    self.pending -= 1;
                    self.deliver();
                }
            }
            Event::Unmasked => {
                for _ in 0..2 {
                    assert_eq!(
                        self.scopes.try_irq(false, || panic!("unmasked delivery")),
                        Err(Rejected::Mask)
                    );
                }
            }
            Event::Nested => {
                // A second failed recovery attempt must not retire the first
                // handler or permit forbidden coordinator work from that IRQ.
                self.scopes
                    .try_with(Scope::Storage, false, || {
                        self.scopes
                            .try_irq(true, || {
                                for _ in 0..2 {
                                    assert_eq!(
                                        self.scopes.try_irq(true, || panic!("nested delivery")),
                                        Err(Rejected::Context)
                                    );
                                    assert!(self.scopes.in_irq());
                                    assert_eq!(
                                        self.scopes.try_with(Scope::Storage, true, || panic!(
                                            "IRQ escaped to storage"
                                        )),
                                        Err(Rejected::Context)
                                    );
                                }
                            })
                            .unwrap();
                        assert!(!self.scopes.in_irq());
                        assert_eq!(
                            self.scopes.try_with(Scope::Storage, false, || panic!(
                                "interrupted scope retired"
                            )),
                            Err(Rejected::Order)
                        );
                    })
                    .unwrap();
            }
            Event::Borrowed => {
                // Even an independently admitted IRQ rank cannot bypass the
                // data borrow. Two failed retries precede a successful retry.
                self.input
                    .try_with(|input| {
                        let before = (input.depth(), input.dropped());
                        for _ in 0..2 {
                            assert_eq!(
                                self.scopes.try_irq(true, || {
                                    self.scopes.try_with(Scope::Input, true, || {
                                        self.input.try_with(|_| panic!("borrow bypass"))
                                    })
                                }),
                                Ok(Ok(Err::<(), _>(Busy)))
                            );
                            assert_eq!((input.depth(), input.dropped()), before);
                        }
                    })
                    .unwrap();
                self.deliver();
            }
            Event::Saturate => {
                for _ in 0..EVENT_QUEUE_CAP + 2 {
                    self.deliver();
                }
            }
            Event::Drain => self.drain(),
            Event::Poll => {
                // The first event prefix delivers a real-policy hardware tick
                // before Poll: polling must never duplicate delayed IRQ time.
                self.scopes
                    .try_with(Scope::Clock, true, || {
                        self.clock
                            .try_with(|clock| {
                                for _ in 0..FALLBACK_POLL_PERIOD + 1 {
                                    assert_eq!(clock.poll_fallback(), self.ticks);
                                }
                            })
                            .unwrap();
                    })
                    .unwrap();
            }
        }
    }

    fn snapshot(&self) -> Snapshot {
        assert!(!self.scopes.in_irq());
        // Taking all ranks again checks that every rejected path retired its
        // own rank; rejected callbacks above must never mutate either object.
        for scope in [
            Scope::Process,
            Scope::Network,
            Scope::Storage,
            Scope::Memory,
            Scope::Input,
            Scope::Clock,
        ] {
            assert_eq!(self.scopes.try_with(scope, true, || ()), Ok(()));
        }
        let (depth, dropped) = self.input.try_with(|i| (i.depth(), i.dropped())).unwrap();
        assert_eq!(depth, self.expected.len());
        assert_eq!(dropped, self.dropped);
        let ticks = self.clock.try_with(|clock| clock.ticks()).unwrap();
        assert_eq!(ticks, self.ticks);
        Snapshot {
            ticks,
            depth,
            dropped,
            pending: self.pending,
        }
    }
}

fn replay(seed: u64) -> Vec<Snapshot> {
    let mut campaign = Campaign::new();
    let mut trace = Vec::new();
    for (operation, event) in schedule(seed).into_iter().enumerate() {
        let snapshot = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            campaign.step(event);
            campaign.snapshot()
        }))
        .unwrap_or_else(|_| {
            panic!("IRQ schedule failed seed={seed} operation={operation} event={event:?}")
        });
        assert!(
            snapshot.depth <= EVENT_QUEUE_CAP,
            "seed={seed} operation={operation}"
        );
        trace.push(snapshot);
    }
    campaign.step(Event::Deliver);
    campaign.drain();
    let final_state = campaign.snapshot();
    assert_eq!((final_state.depth, final_state.pending), (0, 0));
    // Reuse after complete drain must not expose a stale event or stuck borrow.
    campaign.deliver();
    campaign.drain();
    assert_eq!(campaign.snapshot().depth, 0);
    trace.push(final_state);
    trace
}

#[test]
fn seeded_irq_delay_nested_failure_exhaustion_cleanup_and_replay() {
    for seed in SEEDS {
        let trace = replay(seed);
        assert_eq!(trace, replay(seed), "non-replayable seed={seed}");
        assert!(trace.iter().any(|state| state.dropped > 0));
        std::println!(
            "IRQ_SCHEDULE_OK seed={seed} operations={STEPS} final={:?}",
            trace.last().unwrap()
        );
    }
}

#[test]
fn irq_schedule_generator_retains_fixed_seed_and_zero_rejection() {
    assert_eq!(
        &schedule(1)[8..16],
        &[
            Event::Deliver,
            Event::Deliver,
            Event::Deliver,
            Event::Saturate,
            Event::Saturate,
            Event::Deliver,
            Event::Deliver,
            Event::Saturate
        ]
    );
    assert_ne!(schedule(1), schedule(2));
    assert!(std::panic::catch_unwind(|| schedule(0)).is_err());
}
