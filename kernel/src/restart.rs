//! Bounded sliding-window restart admission without process or clock authority.
//!
//! The caller excludes initial starts and reserves before every retry, including
//! retries whose construction fails. Success never refunds a reservation. The
//! first retry is immediately eligible; each reservation delays the next retry
//! by an exponentially increasing, capped interval. Expiration frees window
//! capacity; a wholly expired window resets the next interval to its initial
//! value, but does not cancel an outstanding delay.
//!
//! Readiness queries do not consume attempts. Timestamps older than the last
//! reservation, and unrepresentable next deadlines, fail closed without changing
//! state. Time must be a monotonic tick count in the policy's units.

pub const MAX_RESTARTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub max_restarts: u8,
    pub window: u64,
    pub initial_backoff: u64,
    pub max_backoff: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    Backoff {
        until: u64,
    },
    /// Window capacity, clock reversal or deadline overflow denies admission.
    Exhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    policy: Policy,
    attempts: [u64; MAX_RESTARTS],
    len: usize,
    last: Option<u64>,
    until: u64,
    next_backoff: u64,
}

impl Budget {
    pub const fn new(policy: Policy) -> Option<Self> {
        if policy.max_restarts == 0
            || policy.max_restarts as usize > MAX_RESTARTS
            || policy.window == 0
            || policy.initial_backoff == 0
            || policy.initial_backoff > policy.max_backoff
        {
            return None;
        }
        Some(Self {
            policy,
            attempts: [0; MAX_RESTARTS],
            len: 0,
            last: None,
            until: 0,
            next_backoff: policy.initial_backoff,
        })
    }

    fn live_attempts(&self, now: u64) -> usize {
        self.attempts[..self.len]
            .iter()
            .filter(|&&at| now - at < self.policy.window)
            .count()
    }

    fn delay(&self, live: usize) -> u64 {
        if live == 0 {
            self.policy.initial_backoff
        } else {
            self.next_backoff
        }
    }

    /// Check admission without consuming a retry or advancing the clock record.
    pub fn eligibility(&self, now: u64) -> Decision {
        if self.last.is_some_and(|last| now < last) {
            return Decision::Exhausted;
        }
        let live = self.live_attempts(now);
        if live >= usize::from(self.policy.max_restarts) {
            return Decision::Exhausted;
        }
        if now < self.until {
            return Decision::Backoff { until: self.until };
        }
        if now.checked_add(self.delay(live)).is_none() {
            return Decision::Exhausted;
        }
        Decision::Allowed
    }

    /// Reserve one attempt before constructing a replacement process.
    /// Denied attempts leave the complete budget unchanged.
    pub fn reserve(&mut self, now: u64) -> Decision {
        let decision = self.eligibility(now);
        if decision != Decision::Allowed {
            return decision;
        }
        let live = self.live_attempts(now);
        let delay = self.delay(live);
        let mut retained = 0;
        for index in 0..self.len {
            let at = self.attempts[index];
            if now - at < self.policy.window {
                self.attempts[retained] = at;
                retained += 1;
            }
        }
        self.attempts[retained] = now;
        self.len = retained + 1;
        self.last = Some(now);
        // eligibility checked the same deadline before any mutation.
        self.until = now + delay;
        self.next_backoff = delay.saturating_mul(2).min(self.policy.max_backoff);
        Decision::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy {
            max_restarts: 3,
            window: 100,
            initial_backoff: 2,
            max_backoff: 8,
        }
    }

    #[test]
    fn crash_loop_obeys_backoff_then_exhausts_without_refunding_failures() {
        let mut budget = Budget::new(policy()).unwrap();
        for (at, next) in [(0, 2), (2, 6), (6, 14)] {
            assert_eq!(budget.reserve(at), Decision::Allowed);
            let before = budget;
            for now in at..next {
                let expected = if at == 6 {
                    Decision::Exhausted
                } else {
                    Decision::Backoff { until: next }
                };
                assert_eq!(budget.reserve(now), expected);
                assert_eq!(budget, before);
            }
        }
        assert_eq!(budget.reserve(99), Decision::Exhausted);
    }

    #[test]
    fn sliding_window_expires_each_attempt_at_the_exact_boundary() {
        let mut budget = Budget::new(policy()).unwrap();
        for at in [0, 2, 6] {
            assert_eq!(budget.reserve(at), Decision::Allowed);
        }
        assert_eq!(budget.reserve(99), Decision::Exhausted);
        assert_eq!(budget.reserve(100), Decision::Allowed);
        assert_eq!(budget.len, 3);
        assert_eq!(budget.attempts[..3], [2, 6, 100]);
        assert_eq!(budget.reserve(102), Decision::Backoff { until: 108 });
        assert_eq!(budget.reserve(108), Decision::Allowed);
        assert_eq!(budget.attempts[..2], [100, 108]);
    }

    #[test]
    fn expired_window_resets_exponent_without_canceling_pending_backoff() {
        let mut budget = Budget::new(Policy {
            window: 1,
            ..policy()
        })
        .unwrap();
        assert_eq!(budget.reserve(0), Decision::Allowed);
        assert_eq!(budget.reserve(1), Decision::Backoff { until: 2 });
        assert_eq!(budget.reserve(2), Decision::Allowed);
        assert_eq!(budget.until, 4);
    }

    #[test]
    fn readiness_queries_are_non_consuming_and_clock_reversal_is_immutable() {
        let mut budget = Budget::new(policy()).unwrap();
        assert_eq!(budget.reserve(10), Decision::Allowed);
        let before = budget;
        for _ in 0..100 {
            assert_eq!(budget.eligibility(1000), Decision::Allowed);
            assert_eq!(budget.eligibility(9), Decision::Exhausted);
            assert_eq!(budget.reserve(9), Decision::Exhausted);
            assert_eq!(budget, before);
        }
        assert_eq!(budget.reserve(12), Decision::Allowed);
    }

    #[test]
    fn invalid_bounds_are_rejected_and_full_capacity_is_usable() {
        for invalid in [
            Policy {
                max_restarts: 0,
                ..policy()
            },
            Policy {
                max_restarts: 9,
                ..policy()
            },
            Policy {
                window: 0,
                ..policy()
            },
            Policy {
                initial_backoff: 0,
                ..policy()
            },
            Policy {
                max_backoff: 1,
                ..policy()
            },
        ] {
            assert_eq!(Budget::new(invalid), None);
        }
        let mut budget = Budget::new(Policy {
            max_restarts: 8,
            initial_backoff: 1,
            max_backoff: 1,
            ..policy()
        })
        .unwrap();
        for now in 0..8 {
            assert_eq!(budget.reserve(now), Decision::Allowed);
        }
        assert_eq!(budget.reserve(8), Decision::Exhausted);
        assert_eq!(budget.reserve(100), Decision::Allowed);
    }

    #[test]
    fn exponential_delay_saturates_at_the_cap() {
        let mut budget = Budget::new(Policy {
            max_restarts: 8,
            initial_backoff: 3,
            max_backoff: 10,
            ..policy()
        })
        .unwrap();
        for (now, until) in [(0, 3), (3, 9), (9, 19), (19, 29), (29, 39)] {
            assert_eq!(budget.reserve(now), Decision::Allowed);
            assert_eq!(budget.until, until);
        }
    }

    #[test]
    fn deadline_overflow_and_maximum_clock_cannot_create_a_retry_storm() {
        let mut budget = Budget::new(policy()).unwrap();
        assert_eq!(budget.reserve(u64::MAX - 2), Decision::Allowed);
        let before = budget;
        assert_eq!(
            budget.reserve(u64::MAX - 1),
            Decision::Backoff { until: u64::MAX }
        );
        for _ in 0..100 {
            assert_eq!(budget.reserve(u64::MAX), Decision::Exhausted);
            assert_eq!(budget, before);
        }
        let mut fresh = Budget::new(policy()).unwrap();
        let before = fresh;
        assert_eq!(fresh.reserve(u64::MAX), Decision::Exhausted);
        assert_eq!(fresh, before);
    }

    #[test]
    fn exponential_multiplication_cannot_wrap_to_a_short_delay() {
        let mut budget = Budget::new(Policy {
            initial_backoff: u64::MAX / 2 + 1,
            max_backoff: u64::MAX,
            ..policy()
        })
        .unwrap();
        assert_eq!(budget.reserve(0), Decision::Allowed);
        assert_eq!(budget.next_backoff, u64::MAX);
        assert_eq!(
            budget.reserve(u64::MAX / 2),
            Decision::Backoff {
                until: u64::MAX / 2 + 1
            }
        );
        // The window expired, so initial backoff applies; its deadline still
        // cannot be represented, and no expired history is mutated on denial.
        let before = budget;
        assert_eq!(budget.reserve(u64::MAX / 2 + 1), Decision::Exhausted);
        assert_eq!(budget, before);
    }
}
