//! Assembly-owned entry and return fields for one admitted CPU.
//!
//! These plain records provide layout, not synchronization or CPU selection.
//! After publication Rust must use raw field access with local IF clear and
//! entry exclusion. Never borrow a whole record while assembly owns its fields.

use crate::exception::EntryConfig;

#[repr(C)]
pub struct EntryState {
    pub config: EntryConfig,
    pub parent: u32,
    pub active: u8,
}

impl EntryState {
    pub const fn new() -> Self {
        Self {
            config: EntryConfig {
                slots: [0; 5],
                tops: [0; 5],
                terminal_top: 0,
            },
            parent: 0,
            active: 0,
        }
    }
}

impl Default for EntryState {
    fn default() -> Self {
        Self::new()
    }
}

#[repr(C)]
pub struct ReturnState {
    pub rsp: u64,
    pub rip: u64,
    pub xstate: u64,
    pub segments: u64,
}

impl ReturnState {
    pub const fn new() -> Self {
        Self {
            rsp: 0,
            rip: 0,
            xstate: 0,
            segments: 0,
        }
    }

    /// Owned snapshots only; caller must establish quiescence before sampling
    /// assembly-owned words. Zero is the sole unpublished/retired state.
    pub const fn retired(self) -> bool {
        self.rsp == 0 && self.rip == 0 && self.xstate == 0 && self.segments == 0
    }
}

impl Default for ReturnState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_snapshot_requires_every_pointer_retired() {
        assert!(ReturnState::new().retired());
        for index in 0..4 {
            let mut values = [0; 4];
            values[index] = 0xffff_8000_0000_1000;
            let [rsp, rip, xstate, segments] = values;
            assert!(!ReturnState {
                rsp,
                rip,
                xstate,
                segments
            }
            .retired());
        }
    }

    #[test]
    fn assembly_layout_keeps_config_parent_active_and_return_words_disjoint() {
        assert_eq!(core::mem::offset_of!(EntryState, config), 0);
        assert_eq!(core::mem::offset_of!(EntryState, parent), 88);
        assert_eq!(core::mem::offset_of!(EntryState, active), 92);
        assert_eq!(core::mem::size_of::<EntryState>(), 96);
        assert_eq!(core::mem::offset_of!(ReturnState, rsp), 0);
        assert_eq!(core::mem::offset_of!(ReturnState, rip), 8);
        assert_eq!(core::mem::offset_of!(ReturnState, xstate), 16);
        assert_eq!(core::mem::offset_of!(ReturnState, segments), 24);
        assert_eq!(core::mem::size_of::<ReturnState>(), 32);
        let first = EntryState::new();
        let mut second = EntryState::new();
        second.active = 1;
        second.parent = 128;
        assert_eq!(second.active, 1);
        assert_eq!(second.parent, 128);
        assert_eq!(first.active, 0);
        assert_eq!(first.parent, 0);
    }
}
