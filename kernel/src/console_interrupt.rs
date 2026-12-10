//! One bounded console-interrupt latch owned by one process incarnation.
//!
//! The process manager authenticates access and serializes calls. This policy
//! stores no process identifiers or authority and does not require an input wait.
//! Retirement must disarm it before a process slot is reused.

#[derive(Debug, Default)]
pub struct Interrupt {
    armed: bool,
    pending: bool,
}

impl Interrupt {
    pub const fn new() -> Self {
        Self {
            armed: false,
            pending: false,
        }
    }

    pub const fn armed(&self) -> bool {
        self.armed
    }

    /// Reject duplicate arming without discarding an already pending interrupt.
    pub fn arm(&mut self) -> bool {
        if self.armed {
            return false;
        }
        self.pending = false;
        self.armed = true;
        true
    }

    /// Consume the pending bit, retaining the arm until explicit disarm.
    pub fn take(&mut self) -> Option<bool> {
        self.armed
            .then(|| core::mem::replace(&mut self.pending, false))
    }

    /// Repeated cleanup discards pending input and cannot create a new arm.
    pub fn disarm(&mut self) {
        self.armed = false;
        self.pending = false;
    }

    /// Multiple signals coalesce into one pending interrupt without allocation.
    pub fn signal(&mut self) -> bool {
        if !self.armed {
            return false;
        }
        self.pending = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Interrupt;

    #[test]
    fn unarmed_latch_denies_signal_and_take() {
        let mut interrupt = Interrupt::new();
        assert!(!interrupt.armed());
        assert_eq!(interrupt.take(), None);
        assert!(!interrupt.signal());
        assert_eq!(interrupt.take(), None);
        assert!(interrupt.arm());
        assert_eq!(interrupt.take(), Some(false));
    }

    #[test]
    fn repeated_signals_coalesce_without_exhausting_capacity() {
        let mut interrupt = Interrupt::new();
        assert!(interrupt.arm());
        for _ in 0..10_000 {
            assert!(interrupt.signal());
        }
        assert_eq!(interrupt.take(), Some(true));
        assert_eq!(interrupt.take(), Some(false));
        assert!(interrupt.armed());
        assert!(interrupt.signal());
        assert_eq!(interrupt.take(), Some(true));
        assert_eq!(interrupt.take(), Some(false));
    }

    #[test]
    fn duplicate_arm_preserves_pending_interrupt_and_ownership() {
        let mut interrupt = Interrupt::new();
        assert!(interrupt.arm());
        assert!(!interrupt.arm());
        assert_eq!(interrupt.take(), Some(false));
        assert!(interrupt.signal());
        for _ in 0..32 {
            assert!(!interrupt.arm());
        }
        assert!(interrupt.armed());
        assert_eq!(interrupt.take(), Some(true));
        assert_eq!(interrupt.take(), Some(false));
    }

    #[test]
    fn disarm_discards_pending_and_rejects_stale_signal() {
        let mut interrupt = Interrupt::new();
        assert!(interrupt.arm());
        assert!(interrupt.signal());
        interrupt.disarm();
        assert!(!interrupt.armed());
        assert!(!interrupt.signal());
        assert_eq!(interrupt.take(), None);
        assert!(interrupt.arm());
        assert_eq!(interrupt.take(), Some(false));
    }

    #[test]
    fn replacement_starts_fresh_while_old_incarnation_was_pending() {
        let mut old = Interrupt::new();
        assert!(old.arm());
        assert!(old.signal());
        let mut replacement = Interrupt::default();
        assert!(!replacement.armed());
        assert_eq!(replacement.take(), None);
        assert!(!replacement.signal());
        assert!(replacement.arm());
        assert_eq!(replacement.take(), Some(false));
        assert_eq!(old.take(), Some(true));
    }

    #[test]
    fn repeated_lifecycle_cleanup_cannot_leak_cancellation_between_arms() {
        let mut interrupt = Interrupt::new();
        for cycle in 0..1_000 {
            assert!(interrupt.arm());
            assert_eq!(interrupt.take(), Some(false));
            assert!(interrupt.signal());
            if cycle % 2 == 0 {
                assert_eq!(interrupt.take(), Some(true));
                assert!(interrupt.signal());
            }
            for _ in 0..4 {
                interrupt.disarm();
                assert!(!interrupt.armed());
                assert_eq!(interrupt.take(), None);
                assert!(!interrupt.signal());
            }
        }
        assert!(interrupt.arm());
        assert_eq!(interrupt.take(), Some(false));
    }
}
