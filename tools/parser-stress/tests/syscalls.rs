#[path = "../src/syscalls.rs"]
mod syscalls;

fn command(
    action: u8,
    owner: u8,
    kind: u8,
    call: u8,
    handle: u64,
    rights: u64,
    args: [u64; 5],
) -> [u8; 60] {
    let mut raw = [0; 60];
    raw[..4].copy_from_slice(&[action, owner, kind, call]);
    raw[4..12].copy_from_slice(&handle.to_le_bytes());
    raw[12..20].copy_from_slice(&rights.to_le_bytes());
    for (chunk, value) in raw[20..].chunks_exact_mut(8).zip(args) {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    raw
}

#[test]
fn dispatch_sequence_denies_wrong_kind_right_owner_and_revocation() {
    let records = [
        command(0, 0, 0, 0, 41, 1, [0; 5]),
        command(3, 0, 0, 0, 41, 0, [4096, 128, 0, 0, 0]), // File read.
        command(3, 0, 0, 1, 41, 0, [4096, 128, 0, 0, 0]), // Missing write right.
        command(3, 1, 0, 0, 41, 0, [4096, 128, 0, 0, 0]), // Wrong owner.
        command(3, 0, 0, 6, 41, 0, [0; 5]),               // File cannot authorize process kill.
        command(1, 0, 5, 0, 41, 0, [0; 5]),               // Wrong-kind revoke is inert.
        command(3, 0, 0, 0, 41, 0, [0; 5]),               // Zero-length read.
        command(3, 0, 0, 2, 41, 0, [0; 5]),               // Close admission is not execution.
        command(1, 0, 0, 0, 41, 0, [0; 5]),
        command(3, 0, 0, 0, 41, 0, [4096, 1, 0, 0, 0]), // Revoked handle.
        command(0, 0, 5, 0, 41, 1, [0; 5]),             // Registry reuse with different kind.
        command(3, 0, 5, 6, 41, 0, [0; 5]),
        command(2, 0, 0, 0, 0, 0, [0; 5]),
        command(3, 0, 5, 6, 41, 0, [0; 5]), // Cleanup revoked authority.
    ];
    assert!(syscalls::exercise(&records.concat()));
}

#[test]
fn syscall_argument_boundaries_reserved_fields_overflow_and_all_kinds() {
    for call in 0..10 {
        let valid = match call {
            0 | 1 | 3 | 4 => [4096, 128, 0, 0, 0],
            5 => [10_000, 0, 0, 0, 0],
            7 => [u64::MAX, 0, 0, 0, 0],
            8 => [4096, 16, 0, 0, 0],
            _ => [0; 5],
        };
        for kind in 0..10 {
            let mut records = vec![command(0, 0, kind, call, 41, 3, [0; 5])];
            for handle in [0, 41, u64::MAX] {
                records.push(command(3, 0, kind, call, handle, 0, valid));
            }
            for index in 0..5 {
                for value in [0, 1, 129, 10_001, u64::MAX] {
                    let mut bad = valid;
                    bad[index] = value;
                    records.push(command(3, 0, kind, call, 41, 0, bad));
                }
            }
            // Nonempty stream I/O crossing u64::MAX must reject. File admission
            // does not do the user-copy range validation at this layer.
            records.push(command(3, 0, kind, call, 41, 0, [u64::MAX, 1, 0, 0, 0]));
            assert!(syscalls::exercise(&records.concat()));
        }
    }
}

#[test]
fn full_duplicate_zero_and_cleanup_reuse_preserve_both_owners() {
    let records = [
        command(0, 0, 0, 0, 0, 3, [0; 5]),
        command(0, 0, 0, 0, 1, 3, [0; 5]),
        command(0, 0, 7, 0, 2, 1, [0; 5]),
        command(0, 0, 8, 0, 3, 1, [0; 5]),
        command(0, 0, 2, 0, 4, 1, [0; 5]),
        command(0, 0, 5, 0, 5, 1, [0; 5]), // Exhausted.
        command(0, 0, 5, 0, 1, 1, [0; 5]), // Duplicate.
        command(3, 0, 0, 0, 1, 0, [4096, 128, 0, 0, 0]),
        command(3, 0, 7, 3, 2, 0, [4096, 128, 0, 0, 0]),
        command(3, 0, 8, 4, 3, 0, [4096, 128, 0, 0, 0]),
        command(3, 0, 2, 7, 4, 0, [99, 0, 0, 0, 0]),
        command(0, 1, 1, 0, 1, 1, [0; 5]),
        command(3, 1, 1, 8, 1, 0, [4096, 16, 0, 0, 0]),
        command(3, 1, 1, 9, 1, 0, [0; 5]),
        command(1, 0, 7, 0, 2, 0, [0; 5]),
        command(0, 0, 5, 0, 5, 1, [0; 5]), // Reclaimed slot.
        command(2, 0, 0, 0, 0, 0, [0; 5]),
        command(3, 1, 1, 8, 1, 0, [4096, 16, 0, 0, 0]),
        command(0, 0, 9, 0, 5, u64::MAX, [0; 5]),
        command(3, 0, 9, 6, 5, 0, [0; 5]), // Executable is not Process.
    ];
    assert!(syscalls::exercise(&records.concat()));
}

#[test]
fn empty_trailing_partial_and_excess_commands_are_bounded() {
    for length in 0..60 {
        assert!(syscalls::exercise(&[255; 60][..length]));
    }
    assert!(syscalls::exercise(&vec![255; 65_536]));
}

#[test]
fn retained_syscall_sequence_replays() {
    assert!(syscalls::exercise(include_bytes!(
        "../corpus/syscalls-sequence.bin"
    )));
}
