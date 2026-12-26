//! Real host process stops supplement returned-I/O-error publication tests.
use super::*;
use crate::update_fixtures::RepositoryFixture;
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

fn provision(path: &Path, root: &[u8]) -> Store {
    Store::provision(
        path,
        root,
        &digest(root),
        b"authenticated initial image",
        1,
        7,
    )
    .unwrap()
}

#[test]
fn update_process_stop_child() {
    let Some(path) = std::env::var_os("GENOS_UPDATE_STOP_STORE") else {
        return;
    };
    let path = Path::new(&path);
    let root = read(&path.with_extension("root"), META_LIMIT).unwrap();
    let operation = std::env::var("GENOS_UPDATE_STOP_OPERATION").unwrap();
    if operation == "reopen" {
        drop(Store::open(path).unwrap());
    } else if operation != "provision" {
        let boundary = std::env::var_os("GENOS_UPDATE_STOP_AT").unwrap();
        std::env::remove_var("GENOS_UPDATE_STOP_AT");
        let mut store = Store::open(path).unwrap();
        store.fault.count = 0;
        std::env::set_var("GENOS_UPDATE_STOP_AT", boundary);
        match operation.as_str() {
            "roots" => store
                .advance_roots(&path.with_extension("metadata"))
                .unwrap(),
            "stage" => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(store.stage(
                    &path.with_extension("metadata"),
                    &path.with_extension("targets"),
                ))
                .unwrap(),
            "install" => store.install().unwrap(),
            "activate" => store.activate().unwrap(),
            "boot" | "fallback" => {
                store.boot().unwrap();
            }
            "confirm" => store
                .confirm(store.state.candidate.as_ref().unwrap().attempt)
                .unwrap(),
            "recover" => store.recover().unwrap(),
            _ => panic!("unknown process-stop operation"),
        }
    } else {
        drop(provision(path, &root));
    }
    panic!("child missed requested interruption");
}

fn stop_child(path: &Path, boundary: usize, operation: &str) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "update::crash_tests::update_process_stop_child",
            "--nocapture",
            // The pretty runner prefixes the checkpoint's line when a single
            // test thread is selected. Terse output leaves the protocol intact.
            "--format=terse",
        ])
        .env("GENOS_UPDATE_STOP_STORE", path)
        .env("GENOS_UPDATE_STOP_AT", boundary.to_string())
        .env("GENOS_UPDATE_STOP_OPERATION", operation)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = command.spawn().unwrap();
    // Child::wait closes its owned stdin. Keep the writer alive until death so
    // EOF cannot resume the blocked child while SIGKILL is being delivered.
    let _stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap() == format!("GENOS_UPDATE_STOP {boundary}") {
                let _ = tx.send(());
                return;
            }
        }
    });
    let stopped = rx.recv_timeout(Duration::from_secs(15));
    // kill() sends SIGKILL on this Unix profile; no Rust destructor runs.
    let killed = child.kill();
    let status = child.wait().unwrap();
    reader.join().unwrap();
    stopped.expect("child failed to reach bounded process-stop boundary");
    killed.unwrap();
    assert!(!status.success());
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9));
    }
}

#[test]
fn update_sigkill_provisioning_reopens_complete_state_or_requires_operator_reprovision() {
    let fixture = RepositoryFixture::new();
    let mut outcomes = [0; 2];
    for boundary in 0..17 {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        fs::write(path.with_extension("root"), &fixture.root).unwrap();
        stop_child(&path, boundary, "provision");
        if path.join("state.json").exists() {
            outcomes[1] += 1;
            let mut store = Store::open(&path).unwrap();
            assert_eq!(store.state.stable.release, 7);
            assert_eq!(store.state.metadata[0].as_ref().unwrap(), &fixture.root);
            assert_eq!(store.boot().unwrap().1, 0);
            store.recover().unwrap();
        } else {
            outcomes[0] += 1;
            assert!(Store::open(&path).is_err());
            if path.exists() {
                assert!(Store::provision(
                    &path,
                    &fixture.root,
                    &digest(&fixture.root),
                    b"replacement",
                    1,
                    8
                )
                .is_err());
                // Explicit operator removal of only this incomplete fixture.
                fs::remove_dir_all(&path).unwrap();
            }
            let mut store = provision(&path, &fixture.root);
            assert_eq!(store.boot().unwrap().1, 0);
        }
    }
    assert_eq!(outcomes, [13, 4]);
}

#[test]
fn update_sigkill_each_root_publication_retains_only_complete_trust_and_cleans_scratch() {
    let mut fixture = RepositoryFixture::new();
    fixture.rotate();
    // A second sequential root retains the rotated key.
    let second = read(&fixture.metadata().join("2.root.json"), META_LIMIT).unwrap();
    for boundary in 0..12 {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let mut store = provision(&path, &fixture.root);
        // Retain a high role floor to verify the root's reset is indivisible.
        let mut initial = RepositoryFixture::new();
        initial.version = 10;
        initial.release = 8;
        initial.publish();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(store.stage(&initial.metadata(), &initial.targets()))
            .unwrap();
        store.recover().unwrap();
        drop(store);
        fs::write(path.with_extension("root"), &fixture.root).unwrap();
        let metadata = path.with_extension("metadata");
        fs::create_dir(&metadata).unwrap();
        fs::write(metadata.join("2.root.json"), &second).unwrap();
        fs::write(metadata.join("3.root.json"), fixture.rotated_root_at(3)).unwrap();
        stop_child(&path, boundary, "roots");
        let mut store = Store::open(&path).unwrap();
        let root = validate_metadata(&store.state.metadata).unwrap();
        let expected = if boundary < 4 {
            1
        } else if boundary < 10 {
            2
        } else {
            3
        };
        assert_eq!(root.signed.version.get(), expected);
        assert_eq!(store.state.release_floor, 8);
        assert_eq!(store.boot().unwrap().1, 0);
        if expected >= 2 {
            assert!(store.state.metadata[1].is_none());
            assert!(store.state.metadata[2].is_none());
            fixture.release = 9;
            fixture.sign_with_revoked_key = true;
            fixture.publish();
            assert!(tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
                .is_err());
            assert!(store.state.candidate.is_none());
        }
        assert!(fs::read_dir(&path).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".prepare-")));
        store.recover().unwrap();
    }
}

#[test]
fn update_root_reservation_clock_and_malformed_successor_leave_selected_state_intact() {
    for case in 0..5 {
        let mut fixture = RepositoryFixture::new();
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let mut store = provision(&path, &fixture.root);
        fixture.rotate();
        match case {
            0 => store.state.sequence = u64::MAX - 6,
            1 => store.state.metadata[4] = Some(br#""2099-01-01T00:00:00Z""#.to_vec()),
            2 => fs::write(fixture.metadata().join("2.root.json"), b"truncated").unwrap(),
            3 => fs::write(fixture.metadata().join("2.root.json"), fixture.root_at(3)).unwrap(),
            4 => fs::write(
                fixture.metadata().join("2.root.json"),
                vec![0; META_LIMIT + 1],
            )
            .unwrap(),
            _ => unreachable!(),
        }
        let before = serde_json::to_vec(&store.state).unwrap();
        fs::write(path.join("state.json"), &before).unwrap();
        assert!(store.advance_roots(&fixture.metadata()).is_err());
        assert_eq!(read(&path.join("state.json"), STATE_LIMIT).unwrap(), before);
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.boot().unwrap().1, 0);
        assert_eq!(
            validate_metadata(&store.state.metadata)
                .unwrap()
                .signed
                .version
                .get(),
            1
        );
    }
    let mut fixture = RepositoryFixture::new();
    let parent = tempfile::tempdir().unwrap();
    let mut store = provision(&parent.path().join("store"), &fixture.root);
    fixture.release = 8;
    fixture.rotate();
    store.state.sequence = u64::MAX - 7;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
        .unwrap();
    store.install().unwrap();
    store.activate().unwrap();
    let (_, attempt) = store.boot().unwrap();
    store.confirm(attempt).unwrap();
    assert_eq!(store.state.sequence, u64::MAX);
    assert_eq!(store.boot().unwrap().1, 0);
}

#[test]
fn update_intermediate_key_rotation_resets_floors_even_when_final_keys_return() {
    let mut fixture = RepositoryFixture::new();
    let parent = tempfile::tempdir().unwrap();
    let mut store = provision(&parent.path().join("store"), &fixture.root);
    fixture.release = 8;
    fixture.version = 10;
    fixture.publish();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
        .unwrap();
    store.recover().unwrap();
    fixture.rotate();
    fs::write(
        fixture.metadata().join("3.root.json"),
        fixture.restored_root_at(3),
    )
    .unwrap();
    fixture.version = 1;
    fixture.release = 9;
    // Key 1 is authorized again by root 3, after root 2's durable reset.
    fixture.sign_with_revoked_key = true;
    fixture.publish();
    runtime
        .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
        .unwrap();
    assert_eq!(
        validate_metadata(&store.state.metadata)
            .unwrap()
            .signed
            .version
            .get(),
        3
    );
    assert_eq!(store.state.release_floor, 9);
    store.recover().unwrap();
    assert_eq!(store.boot().unwrap().1, 0);
}

#[test]
fn update_cache_cannot_replace_a_durably_selected_root() {
    let mut fixture = RepositoryFixture::new();
    let parent = tempfile::tempdir().unwrap();
    let mut store = provision(&parent.path().join("store"), &fixture.root);
    fixture.rotate();
    store.advance_roots(&fixture.metadata()).unwrap();
    let before = read(&store.dir.join("state.json"), STATE_LIMIT).unwrap();
    let cache = tempfile::tempdir().unwrap();
    for (name, bytes) in CACHE.iter().zip(&store.state.metadata) {
        if let Some(bytes) = bytes {
            fs::write(cache.path().join(name), bytes).unwrap();
        }
    }
    fs::write(cache.path().join("root.json"), &fixture.root).unwrap();
    assert!(store
        .checkpoint(cache.path())
        .unwrap_err()
        .contains("root changed"));
    assert_eq!(
        read(&store.dir.join("state.json"), STATE_LIMIT).unwrap(),
        before
    );
}

#[test]
fn update_sigkill_every_lifecycle_publication_retains_authorized_recovery() {
    let operations = [
        "stage", "install", "activate", "boot", "confirm", "recover", "fallback",
    ];
    // Every actual boundary from the existing 7 x 37 returned-error matrix.
    let boundaries = [36, 12, 6, 6, 9, 9, 9];
    let mut stopped = 0;
    for (index, operation) in operations.into_iter().enumerate() {
        for boundary in 0..boundaries[index] {
            let mut fixture = RepositoryFixture::new();
            fixture.release = 8;
            fixture.publish();
            let parent = tempfile::tempdir().unwrap();
            let path = parent.path().join("store");
            let mut store = provision(&path, &fixture.root);
            if index >= 1 {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
                    .unwrap();
            }
            if index >= 2 {
                store.install().unwrap();
            }
            if index >= 3 {
                store.activate().unwrap();
            }
            if index >= 4 {
                store.boot().unwrap();
            }
            drop(store);
            fs::write(path.with_extension("root"), &fixture.root).unwrap();
            for (source, destination) in [
                (fixture.metadata(), path.with_extension("metadata")),
                (fixture.targets(), path.with_extension("targets")),
            ] {
                fs::create_dir(&destination).unwrap();
                for entry in fs::read_dir(source).unwrap() {
                    let entry = entry.unwrap();
                    fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
                }
            }
            stop_child(&path, boundary, operation);
            stopped += 1;
            if operation == "stage" {
                assert_eq!(
                    fs::read_dir(&path)
                        .unwrap()
                        .filter(|entry| entry
                            .as_ref()
                            .unwrap()
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".prepare-cache-"))
                        .count(),
                    1
                );
            }
            let mut store = Store::open(&path).unwrap();
            assert_eq!(
                read(&path.join("slot0.img"), IMAGE_LIMIT).unwrap(),
                b"authenticated initial image"
            );
            if operation == "stage" {
                for (index, renamed) in [(4, 4), (1, 10), (2, 16), (3, 22)] {
                    assert_eq!(
                        store.state.metadata[index].is_some(),
                        boundary >= renamed,
                        "checkpoint {index} after stop {boundary}"
                    );
                }
            }
            let confirmed = if operation == "confirm" && boundary >= 4 {
                8
            } else {
                7
            };
            let floor = if index >= 1 || boundary >= 34 { 8 } else { 7 };
            assert_eq!(store.state.stable.release, confirmed);
            assert_eq!(store.state.release_floor, floor);
            store.recover().unwrap();
            assert_eq!(store.state.stable.release, confirmed);
            assert_eq!(store.state.release_floor, floor);
            assert!(store.state.candidate.is_none());
            assert!(!path.join("download.img").exists());
            assert!(fs::read_dir(&path).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".prepare-")));
            assert_eq!(store.boot().unwrap().1, 0);
        }
    }
    assert_eq!(stopped, 87);
}

fn cache_scratch(path: &Path, kept: usize) -> PathBuf {
    let cache = path.join(".prepare-cache-interrupted");
    fs::create_dir(&cache).unwrap();
    for name in CACHE.iter().take(kept) {
        fs::write(cache.join(name), b"incomplete unselected metadata").unwrap();
    }
    fs::write(path.join(".prepare-orphan"), b"partial image").unwrap();
    cache
}

#[test]
fn update_reopen_reclaims_partial_caches_without_using_them_as_trust_even_at_exhaustion() {
    let fixture = RepositoryFixture::new();
    for kept in 0..=CACHE.len() {
        for exhausted in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            let path = parent.path().join("store");
            let mut store = provision(&path, &fixture.root);
            if exhausted {
                store.state.sequence = u64::MAX;
                fs::write(
                    path.join("state.json"),
                    serde_json::to_vec(&store.state).unwrap(),
                )
                .unwrap();
            }
            let before = read(&path.join("state.json"), STATE_LIMIT).unwrap();
            cache_scratch(&path, kept);
            drop(store);
            let mut store = Store::open(&path).unwrap();
            // Each actual removal and the directory sync has two boundaries;
            // the absent-download cleanup contributes its pre-removal boundary.
            assert_eq!(store.fault.count, 2 * kept + 7);
            assert_eq!(read(&path.join("state.json"), STATE_LIMIT).unwrap(), before);
            assert_eq!(store.state.metadata[0].as_ref().unwrap(), &fixture.root);
            assert!(store.state.metadata[4].is_none());
            assert_eq!(store.boot().unwrap().1, 0);
            assert!(fs::read_dir(&path).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".prepare-")));
            drop(store);
            parent.close().unwrap();
        }
    }
}

#[test]
fn update_invalid_cache_inventory_preserves_all_scratch_and_selected_state() {
    let fixture = RepositoryFixture::new();
    for case in 0..6 {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let store = provision(&path, &fixture.root);
        let before = read(&path.join("state.json"), STATE_LIMIT).unwrap();
        let cache = cache_scratch(&path, 1);
        let expected = match case {
            0 => {
                fs::write(cache.join("operator-note"), b"preserve").unwrap();
                "unexpected metadata cache"
            }
            1 => {
                fs::create_dir(cache.join("timestamp.json")).unwrap();
                "invalid metadata cache"
            }
            2 => {
                fs::write(cache.join("targets.json"), vec![0; META_LIMIT + 1]).unwrap();
                "byte budget"
            }
            3 => {
                for name in CACHE.iter().skip(1) {
                    fs::write(cache.join(name), b"partial").unwrap();
                }
                fs::write(cache.join("sixth"), b"preserve").unwrap();
                "metadata cache entry budget"
            }
            4 => {
                for index in 0..33 {
                    fs::create_dir(path.join(format!(".prepare-cache-excess-{index}"))).unwrap();
                }
                "update directory entry budget"
            }
            5 => {
                fs::create_dir(path.join(".prepare-unknown-directory")).unwrap();
                "invalid update preparation"
            }
            _ => unreachable!(),
        };
        drop(store);
        let message = match Store::open(&path) {
            Ok(_) => panic!("invalid cache admitted"),
            Err(message) => message,
        };
        assert!(message.contains(expected), "case {case}: {message}");
        // Even a valid scratch entry encountered before the invalid one stays.
        assert_eq!(
            fs::read(path.join(".prepare-orphan")).unwrap(),
            b"partial image"
        );
        assert_eq!(
            fs::read(cache.join("root.json")).unwrap(),
            b"incomplete unselected metadata"
        );
        assert_eq!(read(&path.join("state.json"), STATE_LIMIT).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn update_cache_cleanup_never_follows_directory_or_file_symlinks() {
    use std::os::unix::fs::symlink;
    let fixture = RepositoryFixture::new();
    for directory_link in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let store = provision(&path, &fixture.root);
        let cache = cache_scratch(&path, 1);
        let outside = parent.path().join("operator-directory");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("root.json"), b"operator fixture").unwrap();
        fs::remove_file(cache.join("root.json")).unwrap();
        if directory_link {
            fs::remove_dir(&cache).unwrap();
            symlink(&outside, &cache).unwrap();
        } else {
            symlink(outside.join("root.json"), cache.join("root.json")).unwrap();
        }
        let before = read(&path.join("state.json"), STATE_LIMIT).unwrap();
        drop(store);
        assert!(Store::open(&path).is_err());
        assert_eq!(
            fs::read(outside.join("root.json")).unwrap(),
            b"operator fixture"
        );
        assert_eq!(
            fs::read(path.join(".prepare-orphan")).unwrap(),
            b"partial image"
        );
        assert_eq!(read(&path.join("state.json"), STATE_LIMIT).unwrap(), before);
    }
}

#[test]
fn update_sigkill_every_cache_cleanup_boundary_reopens_without_changing_selected_trust() {
    let fixture = RepositoryFixture::new();
    for boundary in 0..17 {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let mut store = provision(&path, &fixture.root);
        if boundary % 2 == 1 {
            store.state.sequence = u64::MAX;
            fs::write(
                path.join("state.json"),
                serde_json::to_vec(&store.state).unwrap(),
            )
            .unwrap();
        }
        let before = read(&path.join("state.json"), STATE_LIMIT).unwrap();
        cache_scratch(&path, CACHE.len());
        fs::write(path.with_extension("root"), &fixture.root).unwrap();
        drop(store);
        stop_child(&path, boundary, "reopen");
        let mut store = Store::open(&path).unwrap();
        assert_eq!(read(&path.join("state.json"), STATE_LIMIT).unwrap(), before);
        assert_eq!(store.state.metadata[0].as_ref().unwrap(), &fixture.root);
        assert_eq!(store.state.release_floor, 7);
        assert_eq!(store.boot().unwrap().1, 0);
        assert!(fs::read_dir(&path).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".prepare-")));
        drop(store);
        parent.close().unwrap();
    }
}
