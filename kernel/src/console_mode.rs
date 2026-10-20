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
