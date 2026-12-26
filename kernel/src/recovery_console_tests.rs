use super::*;
use std::{format, string::String, vec, vec::Vec};

fn fixture() -> RamVfs {
    let mut vfs = RamVfs::new();
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    vfs.write("/USER/KEEP", b"acknowledged").unwrap();
    vfs
}

fn output(vfs: &RamVfs, command: &str) -> Vec<String> {
    let mut lines = Vec::new();
    inspect(vfs, command, |line| lines.push(String::from(line)));
    lines
}

fn feed(console: &mut RecoveryConsole, vfs: &RamVfs, bytes: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    for &byte in bytes {
        console.feed(byte, 1, vfs, |line| lines.push(String::from(line)));
    }
    lines
}

fn snapshot(vfs: &RamVfs) -> Vec<(String, NodeKind, Vec<u8>)> {
    vfs.list_root()
        .map(|node| (String::from(node.path()), node.kind(), node.data().to_vec()))
        .collect()
}

#[test]
fn text_inspection_sanitizes_controls_and_wraps_without_losing_bytes() {
    let mut vfs = fixture();
    vfs.write("/USER/TEXT", b"hello\n\x1b[2J\r\t\x00\xff")
        .unwrap();
    assert_eq!(
        output(&vfs, "cat /USER/TEXT"),
        ["hello", "?[2J????", "recovery read complete"]
    );
    vfs.write("/USER/TEXT", &[b'A'; 161]).unwrap();
    let lines = output(&vfs, "cat /USER/TEXT");
    assert_eq!(
        lines[..3].iter().map(String::len).collect::<Vec<_>>(),
        [80, 80, 1]
    );
    assert_eq!(lines[..3].concat(), "A".repeat(161));
}

#[test]
fn binary_export_preserves_empty_and_full_file_exactly() {
    let mut vfs = fixture();
    vfs.write("/USER/EMPTY", b"").unwrap();
    assert_eq!(
        output(&vfs, "export /USER/EMPTY"),
        ["RECOVERY_EXPORT_BEGIN bytes=0", "RECOVERY_EXPORT_END"]
    );
    let bytes: Vec<u8> = (0..512).map(|index| index as u8).collect();
    vfs.write("/USER/BINARY", &bytes).unwrap();
    let lines = output(&vfs, "export /USER/BINARY");
    assert_eq!(lines.len(), 18);
    assert_eq!(lines[0], "RECOVERY_EXPORT_BEGIN bytes=512");
    let mut recovered = Vec::new();
    for line in &lines[1..17] {
        let hex = line.strip_prefix("hex=").unwrap();
        assert_eq!(hex.len(), 64);
        for pair in hex.as_bytes().chunks_exact(2) {
            recovered.push(u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap());
        }
    }
    assert_eq!(recovered, bytes);
    assert_eq!(lines[17], "RECOVERY_EXPORT_END");
}

#[test]
fn unavailable_and_quarantined_status_preserve_the_inspectable_view() {
    let mut vfs = fixture();
    assert_eq!(output(&vfs, "status")[1], "storage status unavailable");
    for status in [
        "state=error",
        "state=readonly",
        "state=readonly\ncommit=unknown\nview=last-acknowledged\nrecovery=remount",
        "state=readonly\ncommit=not-published\nview=last-acknowledged\nrecovery=remount",
    ] {
        vfs.write("/STORAGE.STATUS", status.as_bytes()).unwrap();
        let before = snapshot(&vfs);
        let lines = output(&vfs, "status");
        assert_eq!(lines[0], "recovery view=mounted-ram access=readonly");
        assert_eq!(lines[1..].join("\n"), status);
        assert_eq!(output(&vfs, "cat /USER/KEEP")[0], "acknowledged");
        assert_eq!(snapshot(&vfs), before);
    }
}

#[test]
fn full_namespace_remains_readable_without_allocating_vfs_nodes() {
    let mut vfs = fixture();
    for index in 3..crate::vfs::MAX_NODES {
        vfs.write(&format!("/USER/F{index}"), b"data").unwrap();
    }
    assert_eq!(vfs.touch("/USER/OVER"), Err(crate::vfs::VfsError::NoSpace));
    let before = snapshot(&vfs);
    // The root consumes a node but list_root deliberately omits it.
    assert_eq!(before.len(), crate::vfs::MAX_NODES - 1);
    assert_eq!(output(&vfs, "ls").len(), before.len() + 1);
    assert_eq!(output(&vfs, "cat /USER/KEEP")[0], "acknowledged");
    assert_eq!(snapshot(&vfs), before);
}

#[test]
fn missing_directory_malformed_and_mutating_commands_cannot_change_namespace() {
    let vfs = fixture();
    let before = snapshot(&vfs);
    for command in ["cat /MISSING", "export /USER", "cat /USER"] {
        assert_eq!(output(&vfs, command), ["recovery file unavailable"]);
    }
    for command in [
        "",
        "reboot",
        "shutdown",
        "repair",
        "restore /USER/KEEP",
        "mount rw",
        "touch /USER/NEW",
        "write /USER/KEEP",
        "rm /USER/KEEP",
        "run SHELL.ELF",
        "cat USER/KEEP",
        "cat  /USER/KEEP",
        "cat /USER/KEEP extra",
        "cat\t/USER/KEEP",
        "cat /USER/\x1b",
        "cat /USER/\u{80}",
    ] {
        assert_eq!(
            output(&vfs, command),
            ["recovery command rejected; type help"],
            "{command:?}"
        );
    }
    assert_eq!(
        output(&vfs, &format!("cat /{}", "A".repeat(64))),
        ["recovery command rejected; type help"]
    );
    assert_eq!(snapshot(&vfs), before);
}

#[test]
fn cancelled_and_expired_partial_commands_are_discarded_before_next_command() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    assert_eq!(feed(&mut console, &vfs, b"cat /USER/KEEP\x03"), ["^C"]);
    assert_eq!(feed(&mut console, &vfs, b"status\r\n").len(), 3);
    assert!(feed(&mut console, &vfs, b"cat /USER/KEEP\x1b[").is_empty());
    let mut lines = Vec::new();
    assert_eq!(
        console.expire(11, |line| lines.push(String::from(line))),
        InputEcho::Prompt
    );
    assert_eq!(lines, ["^C"]);
    assert_eq!(feed(&mut console, &vfs, b"help\n").len(), 5);
    assert_eq!(
        console.expire(100, |_| panic!("idle editor emitted output")),
        InputEcho::None
    );
}

#[test]
fn overflow_cannot_execute_a_valid_truncated_prefix_or_be_undone_by_backspace() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    let mut bytes = vec![b' '; LINE_BYTES + 1];
    bytes[..4].copy_from_slice(b"help");
    bytes.extend_from_slice(b"\x7f\n");
    assert_eq!(
        feed(&mut console, &vfs, &bytes),
        ["", "recovery line rejected: limit=80"]
    );
    let exact = format!("help{}\n", " ".repeat(LINE_BYTES - 4));
    assert_eq!(feed(&mut console, &vfs, exact.as_bytes()).len(), 5);
    assert_eq!(feed(&mut console, &vfs, b"helx\x08p\n").len(), 5);
}

#[test]
fn pasted_newlines_never_dispatch_commands_and_repeated_input_stays_usable() {
    let vfs = fixture();
    let before = snapshot(&vfs);
    let mut console = RecoveryConsole::new();
    assert!(feed(&mut console, &vfs, b"\x1b[200~help\nstatus\t\x1b[201~").is_empty());
    assert_eq!(
        feed(&mut console, &vfs, b"\n"),
        ["", "recovery command rejected; type help"]
    );
    for _ in 0..100 {
        let lines = feed(&mut console, &vfs, b"cat /USER/KEEP\r\n");
        assert_eq!(lines, ["", "acknowledged", "recovery read complete"]);
    }
    assert_eq!(snapshot(&vfs), before);
}

#[test]
fn exhausted_paste_is_cancelled_and_tail_is_discarded_until_terminator() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    assert!(feed(&mut console, &vfs, b"\x1b[200~").is_empty());
    assert_eq!(feed(&mut console, &vfs, &[b'A'; 513]), ["^C"]);
    assert!(feed(&mut console, &vfs, b"help\nstatus\n\x1b[201~").is_empty());
    let lines = feed(&mut console, &vfs, b"help\r\n");
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[1], "recovery: help status ls cat /PATH export /PATH");
}

#[test]
fn readonly_remount_requires_an_exact_admitted_command_and_clears_input() {
    let vfs = fixture();
    let before = snapshot(&vfs);
    let mut console = RecoveryConsole::new();
    let mut requests = 0;
    for _ in 0..100 {
        for &byte in b" mount readonly \r\n" {
            if console.feed(byte, 1, &vfs, |_| {}) == InputEcho::MountReadOnly {
                requests += 1;
            }
        }
        assert_eq!(
            feed(&mut console, &vfs, b"cat /USER/KEEP\r")[1],
            "acknowledged"
        );
    }
    assert_eq!(requests, 100);
    assert_eq!(snapshot(&vfs), before);
    // A request alone cannot relabel the view; storage must acknowledge it.
    assert_eq!(
        feed(&mut console, &vfs, b"status\r")[1],
        "recovery view=mounted-ram access=readonly"
    );
    console.mounted_read_only();
    assert_eq!(
        feed(&mut console, &vfs, b"status\r")[1],
        "recovery view=media-snapshot access=readonly"
    );
}

#[test]
fn rejected_cancelled_overflowed_and_pasted_mounts_never_request_device_access() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    let mut rejected = vec![b' '; LINE_BYTES + 1];
    rejected[..14].copy_from_slice(b"mount readonly");
    rejected.extend_from_slice(b"\x08\r");
    for command in [
        b"mount rw\r".as_slice(),
        b"mount readonly extra\r",
        b"mount  readonly\r",
        b"mount readonly\x03",
        b"\x1b[200~mount readonly\nstatus\x1b[201~\r",
        &rejected,
    ] {
        for &byte in command {
            assert_ne!(
                console.feed(byte, 1, &vfs, |_| {}),
                InputEcho::MountReadOnly
            );
        }
        assert_eq!(
            feed(&mut console, &vfs, b"cat /USER/KEEP\r")[1],
            "acknowledged"
        );
    }
}

fn command<const N: usize>(
    console: &mut RecoveryConsole<N>,
    vfs: &RamVfs,
    text: &str,
) -> InputEcho {
    let mut result = InputEcho::None;
    for byte in text.bytes().chain(core::iter::once(b'\r')) {
        result = console.feed(byte, 1, vfs, |_| {});
    }
    result
}

#[test]
fn recovery_write_grants_are_exact_one_use_and_cancelled_by_other_input() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    for denied in [
        "repair",
        "restore begin",
        "restore commit",
        "authorize",
        "authorize repair extra",
    ] {
        assert_eq!(command(&mut console, &vfs, denied), InputEcho::Prompt);
    }
    command(&mut console, &vfs, "authorize repair");
    assert_eq!(
        command(&mut console, &vfs, "repair"),
        InputEcho::Recovery(RecoveryRequest::Repair)
    );
    assert_eq!(command(&mut console, &vfs, "repair"), InputEcho::Prompt);
    for separator in ["help\r", "mount readonly\r", "\x03", "\x1b"] {
        command(&mut console, &vfs, "authorize repair");
        feed(&mut console, &vfs, separator.as_bytes());
        console.expire(100, |_| {});
        assert_eq!(command(&mut console, &vfs, "repair"), InputEcho::Prompt);
    }
    command(&mut console, &vfs, "authorize restore");
    assert_eq!(command(&mut console, &vfs, "repair"), InputEcho::Prompt);
    assert_eq!(
        command(&mut console, &vfs, "restore begin"),
        InputEcho::Prompt
    );
    assert!(!console.uploading);
}

#[test]
fn complete_upload_requires_all_ordered_bytes_and_scrubs_after_dispatch() {
    let vfs = fixture();
    let mut console = RecoveryConsole::new();
    command(&mut console, &vfs, "authorize restore");
    command(&mut console, &vfs, "restore begin");
    for offset in (0..SNAPSHOT_BYTES).step_by(32) {
        assert_eq!(
            command(
                &mut console,
                &vfs,
                &format!("data {offset} {}", "a5".repeat(32))
            ),
            InputEcho::Prompt
        );
    }
    assert!(console.snapshot().iter().all(|byte| *byte == 0xa5));
    assert_eq!(
        command(&mut console, &vfs, "restore commit"),
        InputEcho::Recovery(RecoveryRequest::Restore)
    );
    console.finish_transfer();
    assert!(console.snapshot().iter().all(|byte| *byte == 0));
    assert_eq!(
        command(&mut console, &vfs, "restore commit"),
        InputEcho::Prompt
    );
    assert_eq!(
        command(&mut console, &vfs, "backup"),
        InputEcho::Recovery(RecoveryRequest::Backup)
    );
    console.snapshot_mut().fill(0x5a);
    let mut lines = Vec::new();
    console.emit_backup(|line| lines.push(String::from(line)));
    assert_eq!(lines.len(), SNAPSHOT_BYTES / 32 + 2);
    assert_eq!(lines[0], "RECOVERY_BACKUP_BEGIN bytes=20480");
    assert_eq!(lines[1], format!("hex={}", "5a".repeat(32)));
    assert_eq!(lines.last().unwrap(), "RECOVERY_BACKUP_END");
    console.finish_transfer();
    assert!(console.snapshot().iter().all(|byte| *byte == 0));
}

#[test]
fn upload_failure_cancellation_exhaustion_and_repetition_erase_staging_and_grant() {
    let vfs = fixture();
    let before = snapshot(&vfs);
    let mut console = RecoveryConsole::new();
    for invalid in [
        "data 0 aabb",
        "data 3 aa",
        "data 2 a",
        "data 2 gg",
        "data -1 aa",
        "data 18446744073709551616 aa",
        "restore commit",
        "mount readonly",
        "help",
    ] {
        for _ in 0..3 {
            command(&mut console, &vfs, "authorize restore");
            command(&mut console, &vfs, "restore begin");
            command(&mut console, &vfs, "data 0 aabb");
            assert_eq!(command(&mut console, &vfs, invalid), InputEcho::Prompt);
            assert!(!console.uploading, "{invalid}");
            assert!(console.snapshot().iter().all(|byte| *byte == 0));
            assert_eq!(console.authorization, Authorization::Unarmed);
            assert_eq!(
                command(&mut console, &vfs, "restore commit"),
                InputEcho::Prompt
            );
        }
    }
    for terminator in [
        vec![3],
        [vec![b'x'; LINE_BYTES + 1], vec![13]].concat(),
        vec![27],
    ] {
        command(&mut console, &vfs, "authorize restore");
        command(&mut console, &vfs, "restore begin");
        command(&mut console, &vfs, "data 0 aabb");
        feed(&mut console, &vfs, &terminator);
        console.expire(100, |_| {});
        assert!(!console.uploading);
        assert!(console.snapshot().iter().all(|byte| *byte == 0));
        assert_eq!(
            command(&mut console, &vfs, "restore begin"),
            InputEcho::Prompt
        );
    }
    command(&mut console, &vfs, "authorize restore");
    command(&mut console, &vfs, "restore begin");
    for offset in (0..SNAPSHOT_BYTES).step_by(32) {
        command(
            &mut console,
            &vfs,
            &format!("data {offset} {}", "01".repeat(32)),
        );
    }
    command(&mut console, &vfs, "data 20480 aa");
    assert!(!console.uploading);
    assert!(console.snapshot().iter().all(|byte| *byte == 0));
    assert_eq!(snapshot(&vfs), before);
}

#[test]
fn extended_transfer_requires_exact_tail_and_clears_every_byte() {
    let mut console = RecoveryConsole::<{ SNAPSHOT_BYTES + 3 }>::with_capacity();
    let vfs = fixture();
    for size in ["20480", "20484", "99999999999999999999999", "-1"] {
        command(&mut console, &vfs, "authorize restore");
        command(&mut console, &vfs, &format!("restore begin {size}"));
        assert!(!console.uploading);
        assert_eq!(console.authorization, Authorization::Unarmed);
    }
    for tail in ["restore commit", "data 20480 ffffffff", "data 20480 00ff80"] {
        command(&mut console, &vfs, "authorize restore");
        command(&mut console, &vfs, "restore begin 20483");
        for offset in (0..SNAPSHOT_BYTES).step_by(32) {
            command(
                &mut console,
                &vfs,
                &format!("data {offset} {}", "55".repeat(32)),
            );
        }
        command(&mut console, &vfs, tail);
        if console.uploading {
            assert_eq!(tail, "data 20480 00ff80");
            assert_eq!(
                command(&mut console, &vfs, "restore commit"),
                InputEcho::Recovery(RecoveryRequest::Restore)
            );
            let mut lines = Vec::new();
            console.emit_backup(|line| lines.push(String::from(line)));
            assert_eq!(lines[0], "RECOVERY_BACKUP_BEGIN bytes=20483");
            assert_eq!(lines[641], "hex=00ff80");
            console.finish_transfer();
        } else {
            assert_ne!(tail, "data 20480 00ff80");
        }
        assert!(console.snapshot.iter().all(|b| *b == 0));
    }
}
