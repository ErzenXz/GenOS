use super::{
    has_error_code, ist_index, pic_eoi_policy, process_local, user_flags_valid, EntryConfig,
    ExceptionFrame,
};
use core::mem::{align_of, offset_of, size_of};

#[test]
fn frame_matches_the_assembly_stack_exactly() {
    assert_eq!(size_of::<ExceptionFrame>(), 22 * 8);
    assert_eq!(align_of::<ExceptionFrame>(), 8);
    assert_eq!(offset_of!(ExceptionFrame, registers), 0);
    assert_eq!(offset_of!(ExceptionFrame, vector), 120);
    assert_eq!(offset_of!(ExceptionFrame, error), 128);
    assert_eq!(offset_of!(ExceptionFrame, rip), 136);
    assert_eq!(offset_of!(ExceptionFrame, cs), 144);
    assert_eq!(offset_of!(ExceptionFrame, rflags), 152);
    assert_eq!(offset_of!(ExceptionFrame, rsp), 160);
    assert_eq!(offset_of!(ExceptionFrame, ss), 168);
}

#[test]
fn entry_config_matches_assembly_and_contains_exactly_five_ist_slots() {
    assert_eq!(size_of::<EntryConfig>(), 88);
    assert_eq!(offset_of!(EntryConfig, slots), 0);
    assert_eq!(offset_of!(EntryConfig, tops), 40);
    assert_eq!(offset_of!(EntryConfig, terminal_top), 80);
}

#[test]
fn user_return_flags_preserve_private_state_and_deny_task_or_privilege_modes() {
    assert!(user_flags_valid(0x202));
    for bit in 0..64 {
        let allowed = [0, 1, 2, 4, 6, 7, 8, 9, 10, 11, 16, 18, 21].contains(&bit);
        assert_eq!(user_flags_valid(0x202 | (1 << bit)), allowed, "bit {bit}");
    }
    assert!(!user_flags_valid(0x200));
    assert!(!user_flags_valid(2));
}

#[test]
fn every_vector_has_an_explicit_error_word_policy() {
    let cpu_error_vectors = [8, 10, 11, 12, 13, 14, 17, 21, 29, 30];
    for vector in 0..256 {
        assert_eq!(has_error_code(vector), cpu_error_vectors.contains(&vector));
    }
    assert!(!has_error_code(u64::MAX));
}

#[test]
fn user_fault_recovery_never_accepts_a_kernel_or_machine_fault() {
    let recoverable = [0, 1, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 16, 17, 19, 21];
    for vector in 0..256 {
        for cs in [0x08, 0x09, 0x0a, 0x33] {
            assert_eq!(
                process_local(vector, cs),
                cs == 0x33 && recoverable.contains(&vector)
            );
        }
    }
    assert!(!process_local(u64::MAX, 0x33));
}

#[test]
fn asynchronous_fatal_entries_do_not_share_the_ordinary_irq_stack() {
    let stacks = [
        ist_index(32),
        ist_index(8),
        ist_index(2),
        ist_index(18),
        ist_index(1),
    ];
    for (index, stack) in stacks.iter().enumerate() {
        assert!((1..=7).contains(stack));
        assert!(!stacks[..index].contains(stack));
    }
}

#[test]
fn spurious_pic_interrupts_do_not_acknowledge_an_unasserted_isr_bit() {
    assert_eq!(pic_eoi_policy(7, false), (false, false));
    assert_eq!(pic_eoi_policy(15, false), (true, false));
    assert_eq!(pic_eoi_policy(7, true), (true, false));
    assert_eq!(pic_eoi_policy(15, true), (true, true));
    for irq in 0..16 {
        assert_eq!(pic_eoi_policy(irq, true), (true, irq >= 8));
    }
    assert_eq!(pic_eoi_policy(16, true), (false, false));
}

#[test]
fn return_fault_requires_exact_selector_and_live_hardware_identity() {
    for selector in 0..=u16::MAX {
        for vector in [11, 12, 13, 14] {
            assert_eq!(process_local(vector, selector as u64), selector == 0x33);
        }
        assert_eq!(
            super::kernel_irq_return(0x400000, selector as u64, 0x800000),
            selector == 8
        );
    }
    for bad in [0, 1, 4095, crate::user_copy::USER_BASE, 1 << 47, u64::MAX] {
        assert!(!super::kernel_irq_return(bad, 8, 0x800000));
        assert!(!super::kernel_irq_return(0x400000, 8, bad));
    }
    assert!(!process_local(13, 0x10033));
    for root in [0, 1, 0x1000, 0x2000, 1 << 52, u64::MAX] {
        for published in [0, 0x1000, 0x2000, root] {
            for observed in [0, 0x1000, 0x2000, root] {
                assert_eq!(
                    super::owns_user_entry(root, published, observed),
                    matches!(root, 0x1000 | 0x2000) && root == published && root == observed
                );
            }
        }
    }
}
