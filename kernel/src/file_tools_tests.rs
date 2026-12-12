use super::*;
use crate::{capability::HandleTable, stream::StreamPool};

fn files() -> RamVfs {
    let mut vfs = RamVfs::new();
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    vfs.write("/USER/source", &[b's'; MAX_FILE_BYTES]).unwrap();
    vfs.write("/USER/target", b"keep").unwrap();
    vfs
}

fn collect(vfs: &RamVfs, path: &str) -> FileBuffer {
    let mut source = FileReader::open(vfs, path).unwrap();
    let mut job = CopyJob::new();
    for _ in 0..=MAX_FILE_BYTES / 32 {
        if job.poll(|out| source.read(out)).unwrap().complete {
            return job.finish().unwrap();
        }
    }
    panic!("bounded file failed to finish");
}

#[test]
fn copy_uses_short_real_vfs_reads_and_publishes_only_after_eof() {
    let mut vfs = files();
    let nodes = vfs.count();
    let mut source = FileReader::open(&vfs, "/USER/source").unwrap();
    let mut job = CopyJob::new();
    for bytes in (32..=MAX_FILE_BYTES).step_by(32) {
        assert_eq!(
            job.poll(|out| source.read(out)),
            Ok(CopyProgress {
                bytes,
                complete: false
            })
        );
        assert_eq!(vfs.read("/USER/target").unwrap(), b"keep");
        assert_eq!(vfs.count(), nodes);
    }
    assert!(job.poll(|out| source.read(out)).unwrap().complete);
    // Completed jobs never read again, even when polled by mistake.
    assert!(job.poll(|_| panic!("read after EOF")).unwrap().complete);
    job.finish()
        .unwrap()
        .write_to(&mut vfs, "/USER/target")
        .unwrap();
    assert_eq!(vfs.read("/USER/target").unwrap(), &[b's'; MAX_FILE_BYTES]);
    assert_eq!(vfs.read("/USER/source").unwrap(), &[b's'; MAX_FILE_BYTES]);
    assert_eq!(vfs.count(), nodes);
    vfs.write("/USER/empty", b"").unwrap();
    collect(&vfs, "/USER/empty")
        .write_to(&mut vfs, "/USER/target")
        .unwrap();
    assert_eq!(vfs.read("/USER/target").unwrap(), b"");
}

#[test]
fn cancellation_and_drop_at_every_chunk_preserve_namespace_and_bytes() {
    let vfs = files();
    let usage = Usage::read(&vfs);
    for chunks in 0..=MAX_FILE_BYTES / 32 {
        let mut source = FileReader::open(&vfs, "/USER/source").unwrap();
        let mut job = CopyJob::new();
        for _ in 0..chunks {
            job.poll(|out| source.read(out)).unwrap();
        }
        job.cancel();
        assert_eq!(job.progress().bytes, 0);
        assert!(job.buffer.bytes.iter().all(|b| *b == 0));
        assert_eq!(
            job.poll(|_| panic!("read after cancel")),
            Err(ToolError::Canceled)
        );
        assert!(matches!(job.finish(), Err(ToolError::Canceled)));
        {
            let mut dropped = CopyJob::new();
            dropped.poll(|out| source.read(out)).unwrap();
        }
        assert_eq!(Usage::read(&vfs), usage);
        assert_eq!(vfs.read("/USER/target").unwrap(), b"keep");
        assert_eq!(vfs.read("/USER/source").unwrap(), &[b's'; MAX_FILE_BYTES]);
    }
    assert!(matches!(
        CopyJob::new().finish(),
        Err(ToolError::Incomplete)
    ));
}

#[test]
fn real_stream_partial_io_would_block_eof_and_owner_cleanup() {
    let mut pool = StreamPool::<1, 7>::new();
    let mut reader = HandleTable::<1>::new();
    let mut writer = HandleTable::<1>::new();
    let (read, write) = pool.create((1, &mut reader), (2, &mut writer)).unwrap();
    let mut job = CopyJob::new();
    assert_eq!(
        job.poll(|out| pool.read(&reader, 1, read, out))
            .unwrap()
            .bytes,
        0
    );
    // Transfer a full file through an actual seven-byte stream queue.
    let input = [b'x'; MAX_FILE_BYTES];
    let mut offset = 0;
    while offset < input.len() {
        offset += pool.write(&writer, 2, write, &input[offset..]).unwrap();
        assert!(
            !job.poll(|out| pool.read(&reader, 1, read, out))
                .unwrap()
                .complete
        );
    }
    pool.close_owner(&mut writer, 2);
    assert!(
        job.poll(|out| pool.read(&reader, 1, read, out))
            .unwrap()
            .complete
    );
    let mut vfs = files();
    job.finish()
        .unwrap()
        .write_to(&mut vfs, "/USER/target")
        .unwrap();
    assert_eq!(vfs.read("/USER/target").unwrap(), input);
    pool.close_owner(&mut reader, 1);
    let (read, write) = pool.create((3, &mut reader), (4, &mut writer)).unwrap();
    let mut canceled = CopyJob::new();
    pool.write(&writer, 4, write, b"partial").unwrap();
    canceled
        .poll(|out| pool.read(&reader, 3, read, out))
        .unwrap();
    canceled.cancel();
    pool.close_owner(&mut reader, 3);
    assert_eq!(
        pool.write(&writer, 4, write, b"x"),
        Err(StreamError::BrokenPeer)
    );
    pool.close_owner(&mut writer, 4);
    assert!(pool.create((5, &mut reader), (6, &mut writer)).is_ok());
}

#[test]
fn partial_reader_failure_invalid_count_and_byte_exhaustion_retire_staging() {
    for error in [
        ToolError::Stream(StreamError::InvalidHandle),
        ToolError::InvalidCount,
        ToolError::NoSpace,
    ] {
        let mut job = CopyJob::new();
        for _ in 0..MAX_FILE_BYTES / 32 {
            job.poll(|out| {
                out.fill(b'x');
                Ok(out.len())
            })
            .unwrap();
        }
        let result = job.poll(|_| match error {
            ToolError::Stream(e) => Err(e),
            ToolError::InvalidCount => Ok(2), // quota probe supplied one byte
            ToolError::NoSpace => Ok(1),
            _ => unreachable!(),
        });
        assert_eq!(result, Err(error));
        assert_eq!(job.progress().bytes, 0);
        assert!(job.buffer.bytes.iter().all(|b| *b == 0));
        assert_eq!(job.poll(|_| panic!("read after failure")), Err(error));
        assert!(matches!(job.finish(), Err(e) if e == error));
    }
}

#[test]
fn node_exhaustion_and_bad_destinations_preserve_existing_files_and_reclaim() {
    let mut vfs = files();
    while vfs.count() < MAX_NODES {
        vfs.touch(&std::format!("/f{}", vfs.count())).unwrap();
    }
    let before = Usage::read(&vfs);
    for (path, error) in [
        ("/USER/new", VfsError::NoSpace),
        ("/USER", VfsError::IsDirectory),
        ("/missing/new", VfsError::NotFound),
        ("/USER/target/new", VfsError::NotDirectory),
        ("/USER/..", VfsError::InvalidPath),
    ] {
        assert_eq!(
            collect(&vfs, "/USER/source").write_to(&mut vfs, path),
            Err(error)
        );
        assert_eq!(Usage::read(&vfs), before);
        assert_eq!(vfs.read("/USER/target").unwrap(), b"keep");
    }
    // Overwrite and rename need no additional namespace slot.
    collect(&vfs, "/USER/source")
        .write_to(&mut vfs, "/USER/target")
        .unwrap();
    vfs.rename_file("/USER/source", "/USER/moved", false)
        .unwrap();
    assert_eq!(vfs.count(), MAX_NODES);
    vfs.remove("/USER/target").unwrap();
    collect(&vfs, "/USER/moved")
        .write_to(&mut vfs, "/USER/new")
        .unwrap();
    assert_eq!(vfs.count(), MAX_NODES);
}

#[test]
fn rename_replacement_handles_both_node_orders_and_same_case_alias() {
    for reverse in [false, true] {
        let mut vfs = files();
        if reverse {
            vfs.remove("/USER/source").unwrap();
            vfs.write("/USER/source", &[b's'; MAX_FILE_BYTES]).unwrap();
        }
        let count = vfs.count();
        assert_eq!(
            vfs.rename_file("/user/SOURCE", "/USER/target", false),
            Err(VfsError::Exists)
        );
        assert_eq!(vfs.read("/USER/target").unwrap(), b"keep");
        vfs.rename_file("/user/SOURCE", "/user/SOURCE", false)
            .unwrap();
        assert_eq!(vfs.count(), count);
        vfs.rename_file("/USER/source", "/USER/target", true)
            .unwrap();
        assert_eq!(vfs.read("/USER/source"), Err(VfsError::NotFound));
        assert_eq!(vfs.read("/USER/target").unwrap(), &[b's'; MAX_FILE_BYTES]);
        assert_eq!(vfs.count(), count - 1);
    }
}

#[test]
fn rejected_moves_never_remove_source_or_destination() {
    let mut vfs = files();
    vfs.mkdir("/OTHER").unwrap();
    let too_long = std::format!("/{}", "a".repeat(crate::vfs::MAX_PATH_BYTES));
    for (source, target, error) in [
        ("/missing", "/USER/new", VfsError::NotFound),
        ("/USER", "/OTHER/new", VfsError::IsDirectory),
        ("/USER/source", "/OTHER", VfsError::IsDirectory),
        ("/USER/source", "/", VfsError::InvalidPath),
        ("/USER/source", "/missing/new", VfsError::NotFound),
        ("/USER/source", "/USER/target/new", VfsError::NotDirectory),
        ("/USER/source", "/USER/../new", VfsError::InvalidPath),
        ("/USER/source", too_long.as_str(), VfsError::InvalidPath),
    ] {
        let before = Usage::read(&vfs);
        assert_eq!(vfs.rename_file(source, target, true), Err(error));
        assert_eq!(Usage::read(&vfs), before);
        assert_eq!(vfs.read("/USER/source").unwrap(), &[b's'; MAX_FILE_BYTES]);
        assert_eq!(vfs.read("/USER/target").unwrap(), b"keep");
    }
    let longest = std::format!("/{}", "a".repeat(crate::vfs::MAX_PATH_BYTES - 1));
    vfs.rename_file("/USER/source", &longest, false).unwrap();
    assert_eq!(vfs.read(&longest).unwrap(), &[b's'; MAX_FILE_BYTES]);
}

#[test]
fn line_editor_replaces_deletes_appends_and_preserves_lf_policy() {
    let mut vfs = files();
    vfs.write("/USER/text", b"one\n\nlast").unwrap();
    let mut editor = TextEditor::open(&vfs, "/USER/text").unwrap();
    editor.replace_line(2, b"middle expands").unwrap();
    assert_eq!(editor.data(), b"one\nmiddle expands\nlast");
    editor.replace_line(2, b"two").unwrap();
    editor.replace_line(3, b"third").unwrap();
    assert_eq!(editor.data(), b"one\ntwo\nthird");
    editor.delete_line(1).unwrap();
    editor.append_line(b"four").unwrap();
    assert_eq!(editor.data(), b"two\nthird\nfour\n");
    assert_eq!(vfs.read("/USER/text").unwrap(), b"one\n\nlast");
    editor.finish().write_to(&mut vfs, "/USER/text").unwrap();
    let mut editor = TextEditor::open(&vfs, "/USER/text").unwrap();
    for _ in 0..3 {
        editor.delete_line(1).unwrap();
    }
    assert_eq!(editor.delete_line(1), Err(ToolError::InvalidLine));
    editor.append_line(b"").unwrap();
    assert_eq!(editor.data(), b"\n");
    editor.replace_line(1, b"new").unwrap();
    assert_eq!(editor.data(), b"new\n");
    assert_eq!(editor.replace_line(2, b"x"), Err(ToolError::InvalidLine));
}

#[test]
fn editor_exhaustion_invalid_input_and_cancel_preserve_both_buffers() {
    let mut vfs = files();
    let mut editor = TextEditor::open(&vfs, "/USER/source").unwrap();
    for (line, text, error) in [
        (1, &[b'x'; MAX_FILE_BYTES + 1][..], ToolError::NoSpace),
        (0, b"x", ToolError::InvalidLine),
        (2, b"x", ToolError::InvalidLine),
        (1, b"bad\nline", ToolError::InvalidText),
        (1, b"\x1b", ToolError::InvalidText),
    ] {
        assert_eq!(editor.replace_line(line, text), Err(error));
        assert_eq!(editor.data(), &[b's'; MAX_FILE_BYTES]);
    }
    assert_eq!(editor.append_line(b""), Err(ToolError::NoSpace));
    editor.replace_line(1, b"discard").unwrap();
    let _ = editor.finish();
    assert_eq!(vfs.read("/USER/source").unwrap(), &[b's'; MAX_FILE_BYTES]);
    vfs.write("/USER/binary", b"\r\x1b\xff").unwrap();
    assert!(matches!(
        TextEditor::open(&vfs, "/USER/binary"),
        Err(ToolError::InvalidText)
    ));
    assert!(matches!(
        TextEditor::open(&vfs, "/missing"),
        Err(ToolError::Vfs(VfsError::NotFound))
    ));
    assert!(matches!(
        TextEditor::open(&vfs, "/USER"),
        Err(ToolError::Vfs(VfsError::IsDirectory))
    ));
}

#[test]
fn viewer_sanitizes_all_byte_values_across_short_reads_and_reports_usage() {
    let mut vfs = files();
    let bytes: std::vec::Vec<u8> = (0..=255).collect();
    vfs.write("/USER/view", &bytes).unwrap();
    let mut view = TextView::open(&vfs, "/USER/view").unwrap();
    assert_eq!(view.read(&mut []), 0);
    let mut output = std::vec::Vec::new();
    loop {
        let mut chunk = [0; 3];
        let count = view.read(&mut chunk);
        if count == 0 {
            break;
        }
        output.extend_from_slice(&chunk[..count]);
    }
    let expected: std::vec::Vec<u8> = bytes
        .iter()
        .map(|b| {
            if *b == b'\n' || (b' '..=b'~').contains(b) {
                *b
            } else {
                b'?'
            }
        })
        .collect();
    assert_eq!(output, expected);
    assert_eq!(
        Usage::read(&vfs),
        Usage {
            nodes: 5,
            node_limit: MAX_NODES,
            file_bytes: MAX_FILE_BYTES + 4 + 256,
            per_file_limit: MAX_FILE_BYTES
        }
    );
    assert!(matches!(
        FileReader::open(&vfs, "/USER"),
        Err(VfsError::IsDirectory)
    ));
    assert!(matches!(
        TextView::open(&vfs, "/missing"),
        Err(VfsError::NotFound)
    ));
}
