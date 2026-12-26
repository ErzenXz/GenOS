//! Bounded console mode ownership for an authenticated process incarnation.
//!
//! The process manager validates the caller and serializes access. This state
//! neither authenticates keys nor routes input. Retirement must release the
//! exact owner before its process slot can be reused.

pub use genos_abi::{USER_CONSOLE_MODE_ECHO as ECHO, USER_CONSOLE_MODE_LITERAL as LITERAL};
pub const DEFAULT: u64 = ECHO;
const VALID: u64 = ECHO | LITERAL;

#[derive(Debug)]
pub struct ModeState<K: Copy + Eq> {
    bits: u64,
    saved: u64,
    owner: Option<K>,
}

impl<K: Copy + Eq> ModeState<K> {
    pub const fn new() -> Self {
        Self {
            bits: DEFAULT,
            saved: DEFAULT,
            owner: None,
        }
    }

    pub const fn bits(&self) -> u64 {
        self.bits
    }

    pub const fn owner(&self) -> Option<K> {
        self.owner
    }

    /// First acquisition saves the baseline; later changes retain that snapshot.
    /// Invalid bits and foreign owners leave every field unchanged.
    pub fn set(&mut self, owner: K, bits: u64) -> bool {
        if bits & !VALID != 0 || self.owner.is_some_and(|current| current != owner) {
            return false;
        }
        if self.owner.is_none() {
            self.saved = self.bits;
            self.owner = Some(owner);
        }
        self.bits = bits;
        true
    }

    /// Restore the saved mode only for the exact retiring owner incarnation.
    pub fn release(&mut self, owner: K) -> bool {
        if self.owner != Some(owner) {
            return false;
        }
        self.owner = None;
        self.bits = self.saved;
        true
    }
}

impl<K: Copy + Eq> Default for ModeState<K> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    struct Key {
        slot: u8,
        incarnation: u64,
    }

    const FIRST: Key = Key {
        slot: 0,
        incarnation: 1,
    };
    const FOREIGN: Key = Key {
        slot: 1,
        incarnation: 1,
    };
    const REPLACEMENT: Key = Key {
        slot: 0,
        incarnation: 2,
    };

    #[test]
    fn all_modes_restore_baseline_and_repeated_changes_keep_first_snapshot() {
        for initial in 0..=VALID {
            for later in 0..=VALID {
                let mut mode = ModeState::new();
                assert_eq!(mode.bits(), DEFAULT);
                assert_eq!(mode.owner(), None);
                assert!(mode.set(FIRST, initial));
                assert_eq!(mode.bits(), initial);
                assert_eq!(mode.owner(), Some(FIRST));
                assert!(mode.set(FIRST, later));
                assert_eq!(mode.bits(), later);
                assert!(mode.release(FIRST));
                assert_eq!(mode.bits(), DEFAULT);
                assert_eq!(mode.owner(), None);
                assert!(!mode.release(FIRST));
            }
        }
    }

    #[test]
    fn invalid_bits_cannot_acquire_or_change_an_owned_mode() {
        for invalid in [4, 7, 1 << 63, u64::MAX] {
            let mut mode = ModeState::new();
            assert!(!mode.set(FIRST, invalid));
            assert_eq!(mode.owner(), None);
            assert_eq!(mode.bits(), DEFAULT);
            assert!(mode.set(FIRST, LITERAL));
            assert!(!mode.set(FIRST, invalid));
            assert_eq!(mode.owner(), Some(FIRST));
            assert_eq!(mode.bits(), LITERAL);
            assert!(mode.release(FIRST));
            assert_eq!(mode.bits(), DEFAULT);
        }
    }

    #[test]
    fn exclusive_owner_exhaustion_and_stale_release_preserve_live_mode() {
        let mut mode = ModeState::new();
        assert!(!mode.release(FIRST));
        assert!(mode.set(FIRST, LITERAL));
        for other in [FOREIGN, REPLACEMENT] {
            for bits in 0..=VALID {
                assert!(!mode.set(other, bits));
                assert!(!mode.release(other));
                assert_eq!(mode.owner(), Some(FIRST));
                assert_eq!(mode.bits(), LITERAL);
            }
        }
        assert!(mode.release(FIRST));
        assert!(mode.set(REPLACEMENT, 0));
        assert!(!mode.release(FIRST));
        assert!(!mode.set(FIRST, ECHO));
        assert_eq!(mode.owner(), Some(REPLACEMENT));
        assert_eq!(mode.bits(), 0);
        assert!(mode.release(REPLACEMENT));
        assert_eq!(mode.bits(), DEFAULT);
    }

    #[test]
    fn thousand_cleanup_and_slot_reuse_cycles_preserve_exact_owner() {
        let mut mode = ModeState::new();
        for incarnation in 1..=1000 {
            let key = Key {
                slot: 0,
                incarnation,
            };
            let stale = Key {
                slot: 0,
                incarnation: incarnation - 1,
            };
            assert!(mode.set(key, incarnation & VALID));
            assert!(!mode.release(stale));
            assert!(!mode.set(stale, DEFAULT));
            assert_eq!(mode.owner(), Some(key));
            assert_eq!(mode.bits(), incarnation & VALID);
            assert!(mode.release(key));
            assert!(!mode.release(key));
            assert_eq!(mode.owner(), None);
            assert_eq!(mode.bits(), DEFAULT);
        }
    }
}

/// A temporary overlay on the shell's unchanged mode. The manager authenticates
/// the armed controller and resolves child capabilities before admission.
pub struct Foreground<K: Copy + Eq> {
    controller: Option<K>,
    members: [Option<K>; 3],
    mode: ModeState<K>,
}

impl<K: Copy + Eq> Default for Foreground<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Copy + Eq> Foreground<K> {
    pub const fn new() -> Self {
        Self {
            controller: None,
            members: [None; 3],
            mode: ModeState::new(),
        }
    }

    pub fn enroll(&mut self, controller: K, child: K) -> bool {
        if controller == child
            || self.controller.is_some_and(|key| key != controller)
            || self.contains(child)
        {
            return false;
        }
        let Some(slot) = self.members.iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(child);
        self.controller = Some(controller);
        true
    }

    pub fn contains(&self, key: K) -> bool {
        self.members.contains(&Some(key))
    }

    pub fn accepts(&self, key: K) -> bool {
        self.contains(key) && self.mode.owner().is_none_or(|owner| owner == key)
    }

    pub fn bits(&self, baseline: u64) -> u64 {
        if self.mode.owner().is_some() {
            self.mode.bits()
        } else {
            baseline
        }
    }

    pub fn set(&mut self, key: K, bits: u64) -> bool {
        self.contains(key) && self.mode.set(key, bits)
    }

    pub fn retire(&mut self, key: K) {
        if self.controller == Some(key) {
            *self = Self::new();
        } else if let Some(slot) = self.members.iter_mut().find(|slot| **slot == Some(key)) {
            *slot = None;
            self.mode.release(key);
        }
    }
}

#[cfg(test)]
mod delegation {
    use super::*;

    #[test]
    fn exact_retirement_restores_each_shell_mode_with_live_siblings() {
        for baseline in 0..=VALID {
            let mut group = Foreground::new();
            for generation in 1..=1000 {
                let key = (1, generation);
                let stale = (1, generation - 1);
                let sibling = (2, generation);
                let shell = (0, 1);
                assert!(!group.set(key, 0));
                assert!(group.enroll(shell, key));
                assert!(group.enroll(shell, sibling));
                assert!(group.set(key, baseline ^ VALID));
                group.retire(stale);
                assert_eq!(group.bits(baseline), baseline ^ VALID);
                assert!(!group.accepts(sibling));
                assert!(!group.set(sibling, baseline));
                group.retire(key);
                assert_eq!(group.bits(baseline), baseline);
                assert!(group.accepts(sibling));
                assert!(group.set(sibling, LITERAL));
                group.retire(key);
                assert_eq!(group.bits(baseline), LITERAL);
                group.retire(shell);
                assert_eq!(group.bits(baseline), baseline);
                assert!(!group.accepts(sibling));
            }
        }
    }

    #[test]
    fn enrollment_is_exclusive_bounded_and_reusable() {
        let mut group = Foreground::new();
        assert!(!group.enroll(1, 1));
        for child in 2..=4 {
            assert!(!group.accepts(child));
            assert!(group.enroll(1, child));
            assert!(!group.enroll(1, child));
            assert!(!group.enroll(9, 5));
        }
        assert!(!group.enroll(1, 5));
        assert!(!group.set(5, 0));
        assert!(!group.set(2, 4));
        group.retire(3);
        assert!(group.enroll(1, 5));
        assert!(!group.accepts(3));
        assert!(group.accepts(5));
    }
}
