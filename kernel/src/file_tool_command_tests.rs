use super::*;
use crate::file_tools::Usage;
use crate::vfs::MAX_FILE_BYTES;
use std::borrow::ToOwned;

fn scope(path: &str) -> DirectoryScope {
    DirectoryScope::new(FixedText::from_str(path)).unwrap()
}

fn command(operation: u64, source: &str, argument: &str, line: u64) -> Command {
    Command::from_bytes(operation, source.as_bytes(), argument.as_bytes(), line).unwrap()
}

fn files() -> RamVfs {
    let mut vfs = RamVfs::new();
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    vfs.mkdir("/USER/D").unwrap();
    vfs.write("/USER/A", b"first\nsecond").unwrap();
    vfs.write("/USER/B", b"keep").unwrap();
    vfs.write("/BOOT", b"read only").unwrap();
    vfs
}

#[test]
fn real_commands_resolve_cwd_and_publish_copy_move_and_each_edit() {
    let mut vfs = files();
    let mut cwd = scope("/");
    assert!(cwd.set_current(FixedText::from_str("/USER/D")));
    let effect = command(USER_FILE_TOOL_COPY, "../A", "COPY", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    assert_eq!(effect.target.as_str(), "/USER/D/COPY");
    assert_eq!(vfs.read("/USER/D/COPY").unwrap(), b"first\nsecond");
    assert_eq!(vfs.read("/USER/A").unwrap(), b"first\nsecond");
    command(USER_FILE_TOOL_REPLACE, "COPY", "new", 2)
        .apply(&mut vfs, cwd)
        .unwrap();
    command(USER_FILE_TOOL_APPEND, "COPY", "third", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    command(USER_FILE_TOOL_DELETE, "COPY", "", 1)
        .apply(&mut vfs, cwd)
        .unwrap();
    assert_eq!(vfs.read("/USER/D/COPY").unwrap(), b"new\nthird\n");
    let effect = command(USER_FILE_TOOL_MOVE, "COPY", "../B", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    assert!(effect.moved);
    assert_eq!(effect.source.as_str(), "/USER/D/COPY");
    assert_eq!(effect.target.as_str(), "/USER/B");
    assert_eq!(vfs.read("/USER/D/COPY"), Err(VfsError::NotFound));
    assert_eq!(vfs.read("/USER/B").unwrap(), b"new\nthird\n");
    command(USER_FILE_TOOL_COPY, "/BOOT", "BOOTCOPY", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    assert_eq!(vfs.read("/USER/D/BOOTCOPY").unwrap(), b"read only");
}

#[test]
fn command_shape_rejects_bad_operations_bytes_and_counts_before_staging() {
    for (op, src, arg, line) in [
        (99, b"A".as_slice(), b"B".as_slice(), 0),
        (USER_FILE_TOOL_COPY, b"", b"B", 0),
        (USER_FILE_TOOL_MOVE, b"A", b"", 0),
        (USER_FILE_TOOL_COPY, b"A", b"B", 1),
        (USER_FILE_TOOL_REPLACE, b"A", b"text", 0),
        (USER_FILE_TOOL_REPLACE, b"A", b"text", 1048577),
        (USER_FILE_TOOL_APPEND, b"A", b"text", 1),
        (USER_FILE_TOOL_DELETE, b"A", b"text", 1),
        (USER_FILE_TOOL_DELETE, b"A", b"", u64::MAX),
        (USER_FILE_TOOL_REPLACE, b"A", b"\x1b[2J", 1),
        (USER_FILE_TOOL_APPEND, b"A", b"\xff", 0),
        (USER_FILE_TOOL_COPY, b"A\n", b"B", 0),
    ] {
        assert_eq!(Command::from_bytes(op, src, arg, line), None);
    }
    assert!(Command::from_bytes(USER_FILE_TOOL_COPY, &[b'a'; 65], b"B", 0).is_none());
    assert!(Command::from_bytes(USER_FILE_TOOL_COPY, b"A", &[b'b'; 65], 0).is_none());
    assert!(Command::from_bytes(USER_FILE_TOOL_APPEND, b"A", &[b'b'; 81], 0).is_none());
    assert!(Command::from_bytes(USER_FILE_TOOL_APPEND, b"A", &[b'b'; 80], 0).is_some());
}

#[test]
fn denied_traversals_read_only_names_and_invalid_lines_preserve_the_whole_vfs() {
    let mut vfs = files();
    let expected: std::vec::Vec<_> = vfs
        .list_root()
        .map(|n| (n.path().to_owned(), n.data().to_vec()))
        .collect();
    let usage = Usage::read(&vfs);
    for (op, source, argument, line) in [
        (USER_FILE_TOOL_COPY, "A", "/BOOT", 0),
        (USER_FILE_TOOL_MOVE, "/BOOT", "/USER/B", 0),
        (USER_FILE_TOOL_COPY, "MISSING/../A", "B", 0),
        (USER_FILE_TOOL_COPY, "A/../A", "B", 0),
        (USER_FILE_TOOL_COPY, "A", "MISSING/../B", 0),
        (USER_FILE_TOOL_COPY, "A", "../../USER/B", 0),
        (USER_FILE_TOOL_COPY, "A", "/USER2/B", 0),
        (USER_FILE_TOOL_MOVE, "D", "B", 0),
        (USER_FILE_TOOL_MOVE, "A", "D", 0),
        (USER_FILE_TOOL_REPLACE, "A", "lost", 3),
        (USER_FILE_TOOL_DELETE, "A", "", 3),
        (USER_FILE_TOOL_APPEND, "/BOOT", "lost", 0),
    ] {
        assert!(command(op, source, argument, line)
            .apply(&mut vfs, scope("/USER"))
            .is_err());
        assert_eq!(Usage::read(&vfs), usage);
        assert_eq!(
            vfs.list_root()
                .map(|n| (n.path().to_owned(), n.data().to_vec()))
                .collect::<std::vec::Vec<_>>(),
            expected
        );
    }
    // Even a direct internal struct construction cannot bypass shape checks.
    let mut forged = command(USER_FILE_TOOL_COPY, "A", "B", 0);
    forged.operation = 99;
    assert_eq!(
        forged.apply(&mut vfs, scope("/USER")),
        Err(VfsError::InvalidPath)
    );
}

#[test]
fn exact_limits_failure_cleanup_and_reuse_use_no_temporary_node() {
    let mut vfs = files();
    vfs.write("/USER/A", &[b'a'; MAX_FILE_BYTES]).unwrap();
    while vfs.count() < crate::vfs::MAX_NODES {
        let path = std::format!("/USER/N{}", vfs.count());
        vfs.write(&path, b"node").unwrap();
    }
    let usage = Usage::read(&vfs);
    for _ in 0..8 {
        assert_eq!(
            command(USER_FILE_TOOL_COPY, "A", "NEW", 0).apply(&mut vfs, scope("/USER")),
            Err(VfsError::NoSpace)
        );
        assert_eq!(
            command(USER_FILE_TOOL_APPEND, "A", "", 0).apply(&mut vfs, scope("/USER")),
            Err(VfsError::NoSpace)
        );
        assert_eq!(Usage::read(&vfs), usage);
        assert_eq!(vfs.read("/USER/A").unwrap(), &[b'a'; MAX_FILE_BYTES]);
        assert_eq!(vfs.read("/USER/B").unwrap(), b"keep");
    }
    command(USER_FILE_TOOL_COPY, "A", "B", 0)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    assert_eq!(vfs.read("/USER/B").unwrap(), &[b'a'; MAX_FILE_BYTES]);
    command(USER_FILE_TOOL_MOVE, "A", "NEW", 0)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    assert_eq!(vfs.count(), usage.nodes);
    command(USER_FILE_TOOL_REPLACE, "NEW", "", 1)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    command(USER_FILE_TOOL_APPEND, "NEW", "reused", 0)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    assert_eq!(vfs.read("/USER/NEW").unwrap(), b"reused\n");
}

#[test]
fn binary_edit_denial_and_same_file_operations_have_defined_results() {
    let mut vfs = files();
    vfs.write("/USER/B", b"\x1bbinary").unwrap();
    for operation in [
        USER_FILE_TOOL_APPEND,
        USER_FILE_TOOL_REPLACE,
        USER_FILE_TOOL_DELETE,
    ] {
        let (text, line) = match operation {
            USER_FILE_TOOL_APPEND => ("safe", 0),
            USER_FILE_TOOL_REPLACE => ("safe", 1),
            _ => ("", 1),
        };
        assert!(command(operation, "B", text, line)
            .apply(&mut vfs, scope("/USER"))
            .is_err());
        assert_eq!(vfs.read("/USER/B").unwrap(), b"\x1bbinary");
    }
    command(USER_FILE_TOOL_COPY, "A", "a", 0)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    command(USER_FILE_TOOL_MOVE, "A", "a", 0)
        .apply(&mut vfs, scope("/USER"))
        .unwrap();
    assert_eq!(vfs.read("/USER/a").unwrap(), b"first\nsecond");
}

#[test]
fn large_text_edits_and_copy_preserve_adjacent_files() {
    let mut vfs = RamVfs::new();
    vfs.extend(
        std::vec![0u8; crate::vfs::LARGE_ARENA_BYTES]
            .leak()
            .try_into()
            .unwrap(),
    );
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    let cwd = scope("/USER");
    vfs.write("/USER/DEST", b"old").unwrap();
    vfs.write("/USER/TEXT", &b"a\n".repeat(10000)).unwrap();
    vfs.write("/USER/NEXT", b"untouched").unwrap();
    command(USER_FILE_TOOL_REPLACE, "TEXT", "last", 10000)
        .apply(&mut vfs, cwd)
        .unwrap();
    command(USER_FILE_TOOL_DELETE, "TEXT", "", 9999)
        .apply(&mut vfs, cwd)
        .unwrap();
    command(USER_FILE_TOOL_APPEND, "TEXT", "end", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    command(USER_FILE_TOOL_COPY, "TEXT", "DEST", 0)
        .apply(&mut vfs, cwd)
        .unwrap();
    let bytes = vfs.read("/USER/DEST").unwrap();
    assert_eq!(bytes.len(), 20005);
    assert!(bytes.ends_with(b"a\nlast\nend\n"));
    assert_eq!(vfs.read("/USER/TEXT").unwrap(), bytes);
    assert_eq!(vfs.read("/USER/NEXT").unwrap(), b"untouched");
}
