//! Validation-only sampled-duration accounting, not an interrupt-latency bound.
//!
//! The architecture adapter owns timestamp placement and IF exclusion. A zero
//! limit disables rejection so ordinary validation remains observational. Once
//! configured, an over-budget sample is counted and retained before refusal.
//! One owning CPU serializes observe/reset/configure/snapshot with local IF clear;
//! atomics do not make a multi-field snapshot or concurrent producers coherent.

use core::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub samples: u64,
    pub maximum: u64,
    pub exceeded: u64,
    pub limit: u64,
}

pub struct LatencyBudget {
    samples: AtomicU64,
    maximum: AtomicU64,
    exceeded: AtomicU64,
    limit: AtomicU64,
}

impl LatencyBudget {
    pub const fn new() -> Self {
        Self {
            samples: AtomicU64::new(0),
            maximum: AtomicU64::new(0),
            exceeded: AtomicU64::new(0),
            limit: AtomicU64::new(0),
        }
    }

    /// The owning adapter must exclude observations during reconfiguration.
    /// Clearing samples preserves the configured limit; no failed observation
    /// disappears unless the owner explicitly starts a new campaign.
    pub fn reset(&self) {
        self.samples.store(0, Ordering::Relaxed);
        self.maximum.store(0, Ordering::Relaxed);
        self.exceeded.store(0, Ordering::Relaxed);
    }

    pub fn configure(&self, limit: u64) {
        self.limit.store(limit, Ordering::Relaxed);
    }

    /// Returns false after recording an exceeded limit. The architecture caller
    /// must stop the campaign; this object cannot mask IRQs or halt a CPU.
    pub fn observe(&self, elapsed: u64) -> bool {
        saturating_increment(&self.samples);
        self.maximum.fetch_max(elapsed, Ordering::Relaxed);
        let limit = self.limit.load(Ordering::Relaxed);
        if limit != 0 && elapsed > limit {
            saturating_increment(&self.exceeded);
            false
        } else {
            true
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            samples: self.samples.load(Ordering::Relaxed),
            maximum: self.maximum.load(Ordering::Relaxed),
            exceeded: self.exceeded.load(Ordering::Relaxed),
            limit: self.limit.load(Ordering::Relaxed),
        }
    }
}

impl Default for LatencyBudget {
    fn default() -> Self {
        Self::new()
    }
}

fn saturating_increment(value: &AtomicU64) {
    let current = value.load(Ordering::Relaxed);
    value.store(current.saturating_add(1), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_limit_boundary_repeated_refusal_and_reset() {
        let budget = LatencyBudget::new();
        assert!(budget.observe(u64::MAX));
        budget.configure(100);
        budget.reset();
        assert!(budget.observe(99));
        assert!(budget.observe(100));
        assert!(!budget.observe(101));
        assert!(!budget.observe(200));
        assert!(budget.observe(1));
        assert_eq!(
            budget.snapshot(),
            Snapshot {
                samples: 5,
                maximum: 200,
                exceeded: 2,
                limit: 100
            }
        );
        budget.reset();
        assert_eq!(
            budget.snapshot(),
            Snapshot {
                samples: 0,
                maximum: 0,
                exceeded: 0,
                limit: 100
            }
        );
        assert!(budget.observe(100));
    }

    #[test]
    fn exhausted_counters_do_not_wrap_or_disable_rejection() {
        let budget = LatencyBudget::new();
        budget.configure(1);
        budget.samples.store(u64::MAX - 1, Ordering::Relaxed);
        budget.exceeded.store(u64::MAX - 1, Ordering::Relaxed);
        for _ in 0..3 {
            assert!(!budget.observe(2));
        }
        assert_eq!(
            budget.snapshot(),
            Snapshot {
                samples: u64::MAX,
                maximum: 2,
                exceeded: u64::MAX,
                limit: 1
            }
        );
        budget.configure(0);
        assert!(budget.observe(u64::MAX));
        assert_eq!(budget.snapshot().exceeded, u64::MAX);
    }

    #[test]
    fn independent_cpu_windows_do_not_share_configuration_or_samples() {
        let masked = LatencyBudget::new();
        let irq = LatencyBudget::new();
        masked.configure(1);
        assert!(!masked.observe(2));
        assert_eq!(
            irq.snapshot(),
            Snapshot {
                samples: 0,
                maximum: 0,
                exceeded: 0,
                limit: 0
            }
        );
        assert!(irq.observe(2));
        assert_eq!(masked.snapshot().exceeded, 1);
    }
}
