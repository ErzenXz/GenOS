//! Monotonic logical ticks across the first hardware timer delivery.
//!
//! Polling supplies progress only before hardware ticks begin. The caller must
//! serialize polling and IRQ updates; this object performs no synchronization.

pub const FALLBACK_POLL_PERIOD: usize = 4096;

pub struct Clock {
    ticks: u64,
    fallback_phase: usize,
    hardware_seen: bool,
}

impl Clock {
    pub const fn new() -> Self {
        Self {
            ticks: 0,
            fallback_phase: 0,
            hardware_seen: false,
        }
    }

    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    pub fn poll_fallback(&mut self) -> u64 {
        if !self.hardware_seen {
            self.fallback_phase += 1;
            if self.fallback_phase == FALLBACK_POLL_PERIOD {
                self.fallback_phase = 0;
                self.advance();
            }
        }
        self.ticks
    }

    pub fn hardware_tick(&mut self) -> u64 {
        self.hardware_seen = true;
        self.fallback_phase = 0;
        self.advance();
        self.ticks
    }

    fn advance(&mut self) {
        self.ticks = self.ticks.saturating_add(1);
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// A synchronous exchange suspends the current slice. Preserve one pending
/// preemption across any number of PIT deliveries, just like one PIC line.
/// Compare the raw hardware counter, never synthetic polling progress.
pub fn exchange_preempted(armed: bool, before: u64, after: u64) -> bool {
    armed && before != after
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronous_exchange_coalesces_pit_only_for_an_armed_slice() {
        for after in [6, 100, u64::MAX] {
            assert!(!exchange_preempted(false, 5, after));
            assert!(exchange_preempted(true, 5, after));
            assert!(!exchange_preempted(true, after, after));
        }
        assert!(exchange_preempted(true, u64::MAX, 0));
    }

    #[test]
    fn hardware_disabled_polling_keeps_progress_and_a_bounded_phase() {
        let mut clock = Clock::new();
        for poll in 1..=FALLBACK_POLL_PERIOD * 4 + 17 {
            assert_eq!(clock.poll_fallback(), (poll / FALLBACK_POLL_PERIOD) as u64);
            assert_eq!(clock.fallback_phase, poll % FALLBACK_POLL_PERIOD);
        }
        assert!(!clock.hardware_seen);
    }

    #[test]
    fn first_hardware_tick_preserves_every_fallback_boundary() {
        for phase in 0..FALLBACK_POLL_PERIOD {
            let mut clock = Clock {
                ticks: 3,
                fallback_phase: phase,
                hardware_seen: false,
            };
            assert_eq!(clock.ticks(), 3);
            assert_eq!(clock.hardware_tick(), 4);
            assert_eq!(clock.fallback_phase, 0);
            for _ in 0..2 {
                assert_eq!(clock.poll_fallback(), 4);
            }
            assert_eq!(clock.hardware_tick(), 5);
        }
    }

    #[test]
    fn polling_and_hardware_interleavings_never_reverse_or_double_count() {
        for first_irq in [
            0,
            1,
            FALLBACK_POLL_PERIOD - 1,
            FALLBACK_POLL_PERIOD,
            FALLBACK_POLL_PERIOD + 1,
            FALLBACK_POLL_PERIOD * 2 - 1,
            FALLBACK_POLL_PERIOD * 2,
            FALLBACK_POLL_PERIOD * 2 + 1,
        ] {
            let mut clock = Clock::new();
            for _ in 0..first_irq {
                clock.poll_fallback();
            }
            let fallback_ticks = (first_irq / FALLBACK_POLL_PERIOD) as u64;
            assert_eq!(clock.hardware_tick(), fallback_ticks + 1);
            for irq in 2..=8 {
                for _ in 0..17 {
                    assert_eq!(clock.poll_fallback(), fallback_ticks + irq - 1);
                }
                assert_eq!(clock.hardware_tick(), fallback_ticks + irq);
            }
        }
    }

    #[test]
    fn hardware_from_boot_stops_fallback_across_multiple_poll_periods() {
        let mut clock = Clock::new();
        assert_eq!(clock.hardware_tick(), 1);
        for _ in 0..FALLBACK_POLL_PERIOD * 2 + 1 {
            assert_eq!(clock.poll_fallback(), 1);
            assert_eq!(clock.fallback_phase, 0);
        }
        assert_eq!(clock.hardware_tick(), 2);
    }

    #[test]
    fn logical_ticks_saturate_through_polling_and_hardware_transition() {
        let mut clock = Clock {
            ticks: u64::MAX - 1,
            fallback_phase: FALLBACK_POLL_PERIOD - 1,
            hardware_seen: false,
        };
        assert_eq!(clock.poll_fallback(), u64::MAX);
        for _ in 0..FALLBACK_POLL_PERIOD {
            assert_eq!(clock.poll_fallback(), u64::MAX);
        }
        assert_eq!(clock.hardware_tick(), u64::MAX);
        assert_eq!(clock.hardware_tick(), u64::MAX);
        assert_eq!(clock.poll_fallback(), u64::MAX);
        assert_eq!(clock.fallback_phase, 0);

        let mut hardware_clock = Clock {
            ticks: u64::MAX - 1,
            fallback_phase: 0,
            hardware_seen: true,
        };
        assert_eq!(hardware_clock.hardware_tick(), u64::MAX);
        assert_eq!(hardware_clock.hardware_tick(), u64::MAX);
    }
}

/// One terminal coordinator, never updated by hardware interrupt callbacks.
/// An idle iteration performed no dispatch. A wake is the first dispatch
/// after one or more such iterations, regardless of the number of IRQs.
#[cfg(any(test, feature = "performance-metrics"))]
#[derive(Clone, Copy, Default)]
pub struct TerminalActivity {
    polling: bool,
    pub polls: u64,
    pub wakes: u64,
    pub poll_tsc: u64,
    pub total_tsc: u64,
}

#[cfg(any(test, feature = "performance-metrics"))]
impl TerminalActivity {
    pub const fn new() -> Self {
        Self {
            polling: false,
            polls: 0,
            wakes: 0,
            poll_tsc: 0,
            total_tsc: 0,
        }
    }

    pub fn finish(&mut self, dispatched: bool, elapsed: u64) {
        self.total_tsc = self.total_tsc.saturating_add(elapsed);
        if !dispatched {
            self.polls = self.polls.saturating_add(1);
            self.poll_tsc = self.poll_tsc.saturating_add(elapsed);
        } else if self.polling {
            self.wakes = self.wakes.saturating_add(1);
        }
        self.polling = !dispatched;
    }
}

#[cfg(test)]
mod activity_tests {
    use super::TerminalActivity;

    #[test]
    fn only_count_dispatch_after_idle_and_clear_pending_wake() {
        let mut a = TerminalActivity::new();
        for dispatched in [true, false, false, true, true, false, true] {
            a.finish(dispatched, 10);
        }
        assert_eq!((a.polls, a.wakes, a.poll_tsc, a.total_tsc), (3, 2, 30, 70));
        a.finish(true, 0);
        assert_eq!(a.wakes, 2);
    }

    #[test]
    fn exhausted_time_and_event_counts_do_not_wrap() {
        let mut a = TerminalActivity {
            polls: u64::MAX,
            wakes: u64::MAX,
            ..TerminalActivity::new()
        };
        a.finish(false, u64::MAX);
        a.finish(false, 1);
        a.finish(true, 1);
        assert_eq!([a.polls, a.wakes, a.poll_tsc, a.total_tsc], [u64::MAX; 4]);
    }
}
