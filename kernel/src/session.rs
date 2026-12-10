//! Boot-local shell restart budget. Success does not refill it: repeated failures
//! must reach an explicit terminal outcome rather than monopolizing the machine.

pub const SHELL_RESTART_LIMIT: u8 = 3;

#[derive(Default)]
pub struct RestartBudget {
    attempts: u8,
}

impl RestartBudget {
    pub const fn new() -> Self {
        Self { attempts: 0 }
    }

    /// Reserve before allocation so unsuccessful launches consume the budget too.
    pub fn reserve(&mut self) -> bool {
        if self.attempts == SHELL_RESTART_LIMIT {
            return false;
        }
        self.attempts += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_and_failed_launches_share_a_finite_boot_budget() {
        let mut budget = RestartBudget::new();
        for _ in 0..SHELL_RESTART_LIMIT {
            assert!(budget.reserve());
        }
        for _ in 0..1024 {
            assert!(!budget.reserve());
        }
    }

    #[test]
    fn a_new_boot_has_an_independent_budget() {
        let mut exhausted = RestartBudget::new();
        for _ in 0..SHELL_RESTART_LIMIT {
            assert!(exhausted.reserve());
        }
        assert!(!exhausted.reserve());
        assert!(RestartBudget::new().reserve());
        assert!(!exhausted.reserve());
    }
}
