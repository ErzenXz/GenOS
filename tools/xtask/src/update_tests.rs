use super::*;
use crate::update_fixtures::RepositoryFixture;

fn setup(fixture: &RepositoryFixture) -> (tempfile::TempDir, Store) {
    let parent = tempfile::tempdir().unwrap();
    let store = Store::provision(
        &parent.path().join("store"),
        &fixture.root,
        &digest(&fixture.root),
        b"confirmed initial image",
        1,
        0,
    )
    .unwrap();
    (parent, store)
}

fn stage(store: &mut Store, fixture: &RepositoryFixture) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
}

fn reopen(store: Store) -> Store {
    let path = store.dir.clone();
    drop(store);
    Store::open(&path).unwrap()
}

#[test]
fn update_provision_requires_out_of_band_pin_and_exclusive_store() {
    let fixture = RepositoryFixture::new();
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("store");
    assert!(Store::provision(&path, &fixture.root, "wrong", b"initial", 1, 0).is_err());
    assert!(!path.exists());
    assert!(Store::provision(&path, &fixture.root, &digest(&fixture.root), b"", 1, 0).is_err());
    assert!(!path.exists());
    let (_parent, store) = setup(&fixture);
    assert!(Store::open(&store.dir).is_err());
    assert!(Store::provision(
        &store.dir,
        &fixture.root,
        &digest(&fixture.root),
        b"initial",
        1,
        0
    )
    .is_err());
    let store = reopen(store);
    assert_eq!(store.state.stable.release, 0);
}

#[test]
fn update_provision_interruption_requires_complete_state_or_explicit_operator_recovery() {
    let fixture = RepositoryFixture::new();
    let mut outcomes = [0; 4]; // injected errors, controls, incomplete, selected
    for boundary in 0..=17 {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("store");
        let result = Store::provision_with_fault(
            &path,
            &fixture.root,
            &digest(&fixture.root),
            b"authenticated initial image",
            1,
            7,
            Fault {
                at: Some(boundary),
                count: 0,
            },
        );
        match result {
            Err(message) => {
                assert!(message.starts_with("injected update interruption"));
                outcomes[0] += 1;
            }
            Ok(store) => {
                assert_eq!(store.fault.count, 17);
                outcomes[1] += 1;
            }
        }
        if path.exists() {
            // Even an incomplete store is never silently replaced by provision.
            assert!(Store::provision(
                &path,
                &fixture.root,
                &digest(&fixture.root),
                b"replacement",
                1,
                8
            )
            .is_err());
        }
        if path.join("state.json").exists() {
            outcomes[3] += 1;
            let mut store = Store::open(&path).unwrap();
            assert_eq!(store.state.sequence, 1);
            assert_eq!(store.state.stable.release, 7);
            assert_eq!(store.state.release_floor, 7);
            assert_eq!(store.state.metadata[0].as_ref().unwrap(), &fixture.root);
            assert!(store.state.candidate.is_none());
            let (image, token) = store.boot().unwrap();
            assert_eq!(token, 0);
            assert_eq!(
                read(&image, IMAGE_LIMIT).unwrap(),
                b"authenticated initial image"
            );
            store.recover().unwrap();
            assert!(Store::open(&path).is_err()); // recovered owner still exclusive
        } else {
            outcomes[2] += 1;
            assert!(Store::open(&path).is_err());
            // Explicit operator recovery is allowed only before any state was
            // published. These bytes belong solely to this private test fixture.
            if path.exists() {
                fs::remove_dir_all(&path).unwrap();
            }
            let mut store = Store::provision(
                &path,
                &fixture.root,
                &digest(&fixture.root),
                b"authenticated initial image",
                1,
                7,
            )
            .unwrap();
            assert_eq!(store.boot().unwrap().1, 0);
        }
    }
    assert_eq!(outcomes, [17, 1, 13, 5]);
}

#[test]
fn update_drop_unlocks_even_with_an_inherited_open_description() {
    let fixture = RepositoryFixture::new();
    let (_parent, store) = setup(&fixture);
    let inherited = store._lock.try_clone().unwrap();
    let dir = store.dir.clone();
    drop(store);
    let reopened = Store::open(&dir).unwrap();
    assert!(Store::open(&dir).is_err());
    drop(reopened);
    drop(inherited);
}

#[test]
fn update_relative_provision_child() {
    if std::env::var_os("GENOS_UPDATE_RELATIVE_CHILD").is_none() {
        return;
    }
    let fixture = RepositoryFixture::new();
    let mut store = Store::provision(
        Path::new("store"),
        &fixture.root,
        &digest(&fixture.root),
        b"initial",
        1,
        0,
    )
    .unwrap();
    assert_eq!(store.boot().unwrap().0, Path::new("store/slot0.img"));
    assert!(Path::new("store/state.json").is_file());
}

#[test]
fn update_bare_relative_store_provisions_successfully_in_a_child_cwd() {
    let parent = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "update::tests::update_relative_provision_child",
            "--nocapture",
        ])
        .env("GENOS_UPDATE_RELATIVE_CHILD", "1")
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(parent.path().join("store/state.json").is_file());
}

#[test]
fn update_separates_verification_installation_activation_and_health() {
    let fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    assert!(store.install().is_err());
    assert!(store.activate().is_err());
    assert!(store.confirm(1).is_err());
    stage(&mut store, &fixture).unwrap();
    assert_eq!(
        store.state.candidate.as_ref().unwrap().phase,
        Phase::Verified
    );
    assert!(!store.dir.join("slot1.img").exists());
    assert_eq!(store.boot().unwrap().1, 0);
    assert!(store.activate().is_err());
    assert!(stage(&mut store, &fixture).is_err());
    store.install().unwrap();
    assert_eq!(store.boot().unwrap().1, 0);
    assert!(store.install().is_err());
    store.activate().unwrap();
    let mut store = reopen(store);
    let (path, attempt) = store.boot().unwrap();
    assert_eq!(read(&path, IMAGE_LIMIT).unwrap(), fixture.payload);
    assert_ne!(attempt, 0);
    assert!(store.confirm(attempt - 1).is_err());
    store.confirm(attempt).unwrap();
    assert!(store.confirm(attempt).is_err());
    let mut store = reopen(store);
    assert_eq!(store.state.stable.release, 1);
    assert!(store.state.candidate.is_none());
    assert!(!store.dir.join("download.img").exists());
    assert_eq!(store.boot().unwrap().0, path);
    assert!(stage(&mut store, &fixture).is_err());
}

#[test]
fn update_unconfirmed_boot_falls_back_without_lowering_floors() {
    let mut fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    stage(&mut store, &fixture).unwrap();
    store.install().unwrap();
    store.activate().unwrap();
    let (_, stale) = store.boot().unwrap();
    let mut store = reopen(store);
    assert_eq!(store.boot().unwrap().0, store.dir.join("slot0.img"));
    assert_eq!(store.state.release_floor, 1);
    assert!(store.state.candidate.is_none());
    assert!(store.confirm(stale).is_err());
    stage(&mut store, &fixture).unwrap();
    store.install().unwrap();
    store.activate().unwrap();
    let (_, fresh) = store.boot().unwrap();
    assert_ne!(fresh, stale);
    assert!(store.confirm(stale).is_err());
    store.recover().unwrap();
    fixture.version = 2;
    fixture.payload = b"changed same release".to_vec();
    fixture.publish();
    assert!(stage(&mut store, &fixture).is_err());
    assert_eq!(store.state.release_floor, 1);
}

#[test]
fn update_rejects_corruption_truncation_expiry_compatibility_and_exhaustion() {
    for case in 0..9 {
        let mut fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        match case {
            0 => {
                fs::write(fixture.targets().join("genos.img"), b"bad").unwrap();
            }
            1 => {
                let path = fixture.metadata().join("timestamp.json");
                let mut bytes = read(&path, META_LIMIT).unwrap();
                bytes.truncate(bytes.len() / 2);
                fs::write(path, bytes).unwrap();
            }
            2 => {
                fixture.expires = "2000-01-01T00:00:00Z".into();
                fixture.publish();
            }
            3 => {
                fixture.abi = 2;
                fixture.publish();
            }
            4 => {
                fixture.payload.clear();
                fixture.publish();
            }
            5 => {
                fs::write(
                    fixture.metadata().join("targets.json"),
                    vec![b' '; META_LIMIT + 1],
                )
                .unwrap();
            }
            6 => {
                fixture.payload = vec![0; IMAGE_LIMIT + 1];
                fixture.publish();
            }
            7 => {
                let path = fixture.metadata().join("timestamp.json");
                let mut value: serde_json::Value =
                    serde_json::from_slice(&read(&path, META_LIMIT).unwrap()).unwrap();
                value["signed"]["version"] = 4.into(); // signature no longer matches
                fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
            }
            8 => {
                fixture.profile = "wrong-architecture";
                fixture.publish();
            }
            _ => unreachable!(),
        }
        assert!(stage(&mut store, &fixture).is_err(), "case {case}");
        assert!(store.state.candidate.is_none());
        assert_eq!(store.state.release_floor, 0);
        assert_eq!(store.boot().unwrap().1, 0);
    }
}

#[test]
fn update_root_work_budget_and_version_exhaustion_are_bounded() {
    let fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    fixture.root_chain(17);
    assert!(stage(&mut store, &fixture).is_err());
    let mut store = reopen(store);
    let root: Signed<Root> =
        serde_json::from_slice(store.state.metadata[0].as_ref().unwrap()).unwrap();
    assert_eq!(root.signed.version.get(), 17);
    stage(&mut store, &fixture).unwrap();
    let root = fixture.root_at(u64::MAX);
    let parent = tempfile::tempdir().unwrap();
    assert!(Store::provision(
        &parent.path().join("store"),
        &root,
        &digest(&root),
        b"initial",
        1,
        0
    )
    .is_err());
    assert!(!parent.path().join("store").exists());
}

#[test]
fn update_metadata_rollback_and_clock_rollback_survive_restart() {
    let mut fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    fixture.version = 3;
    fixture.publish();
    stage(&mut store, &fixture).unwrap();
    store.recover().unwrap();
    let mut store = reopen(store);
    fixture.version = 2;
    fixture.release = 2;
    fixture.publish();
    assert!(stage(&mut store, &fixture).is_err());
    let mut next = store.state.clone();
    next.metadata[4] = Some(br#""2099-01-01T00:00:00Z""#.to_vec());
    store.commit(next).unwrap();
    let mut store = reopen(store);
    fixture.version = 4;
    fixture.publish();
    assert!(stage(&mut store, &fixture).is_err());
    assert!(store.state.candidate.is_none());
}

#[test]
fn update_rotation_and_revocation_persist_even_when_later_refresh_fails() {
    let mut fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    fixture.rotate();
    fixture.sign_with_revoked_key = true;
    fixture.publish();
    assert!(stage(&mut store, &fixture).is_err());
    let mut store = reopen(store);
    let root: Signed<Root> =
        serde_json::from_slice(store.state.metadata[0].as_ref().unwrap()).unwrap();
    assert_eq!(root.signed.version.get(), 2);
    fs::remove_file(fixture.metadata().join("2.root.json")).unwrap();
    assert!(stage(&mut store, &fixture).is_err());
    fixture.sign_with_revoked_key = false;
    fixture.publish();
    stage(&mut store, &fixture).unwrap();
    assert_eq!(store.state.candidate.as_ref().unwrap().image.release, 1);
}

#[test]
fn update_every_role_expiry_and_both_rotation_thresholds_are_enforced() {
    for role in ["root", "timestamp", "snapshot", "targets"] {
        let mut fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        fixture.expired_role = Some(role);
        if role == "root" {
            fixture.rotate();
        } else {
            fixture.publish();
        }
        assert!(stage(&mut store, &fixture).is_err(), "expired {role}");
        assert!(store.state.candidate.is_none());
    }
    for missing in 0..2 {
        let mut fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        fixture.rotate();
        let path = fixture.metadata().join("2.root.json");
        let mut root: serde_json::Value =
            serde_json::from_slice(&read(&path, META_LIMIT).unwrap()).unwrap();
        root["signatures"].as_array_mut().unwrap().remove(missing);
        fs::write(path, serde_json::to_vec(&root).unwrap()).unwrap();
        assert!(stage(&mut store, &fixture).is_err());
        let root: Signed<Root> =
            serde_json::from_slice(store.state.metadata[0].as_ref().unwrap()).unwrap();
        assert_eq!(root.signed.version.get(), 1);
    }
}

#[test]
fn update_failed_snapshot_refresh_still_retains_timestamp_floor() {
    let mut fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    fixture.version = 3;
    fixture.publish();
    fs::write(fixture.metadata().join("snapshot.json"), b"broken").unwrap();
    assert!(stage(&mut store, &fixture).is_err());
    let mut store = reopen(store);
    fixture.version = 2;
    fixture.publish();
    assert!(stage(&mut store, &fixture).is_err());
    assert!(store.state.candidate.is_none());
}

#[test]
fn update_early_root_failure_preserves_snapshot_key_reset_but_not_later_floor_loss() {
    for early_failure in [true, false] {
        let mut fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        fixture.version = 10;
        fixture.publish();
        stage(&mut store, &fixture).unwrap();
        store.recover().unwrap();
        fixture.rotate_snapshot();
        fixture.version = 2;
        fixture.release = 2;
        fixture.publish();
        let broken = if early_failure {
            fixture.metadata().join("3.root.json")
        } else {
            fixture.metadata().join("snapshot.json")
        };
        fs::write(&broken, b"broken").unwrap();
        assert!(stage(&mut store, &fixture).is_err());
        let mut store = reopen(store);
        let root = validate_metadata(&store.state.metadata).unwrap();
        assert_eq!(root.signed.version.get(), 2);
        assert_eq!(store.state.release_floor, 1);
        if early_failure {
            assert!(store.state.metadata[1].is_none());
            assert!(store.state.metadata[2].is_none());
            fs::remove_file(&broken).unwrap();
        } else {
            let timestamp: Signed<Timestamp> =
                serde_json::from_slice(store.state.metadata[1].as_ref().unwrap()).unwrap();
            assert_eq!(timestamp.signed.version.get(), 2);
            fixture.version = 1;
            fixture.publish();
            assert!(stage(&mut store, &fixture).is_err());
            fixture.version = 2;
        }
        fixture.publish();
        stage(&mut store, &fixture).unwrap();
        assert_eq!(store.state.release_floor, 2);
        store.recover().unwrap();
    }
}

#[test]
fn update_incomplete_cache_never_replaces_reopenable_selected_trust() {
    let fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    stage(&mut store, &fixture).unwrap();
    store.recover().unwrap();
    let before = read(&store.dir.join("state.json"), STATE_LIMIT).unwrap();
    for missing in [true, false] {
        for damaged in 0..CACHE.len() {
            let cache = tempfile::tempdir().unwrap();
            for (i, name) in CACHE.iter().enumerate() {
                if i == damaged {
                    if !missing {
                        fs::write(cache.path().join(name), b"truncated").unwrap();
                    }
                } else {
                    fs::write(
                        cache.path().join(name),
                        store.state.metadata[i].as_ref().unwrap(),
                    )
                    .unwrap();
                }
            }
            assert!(store.checkpoint(cache.path()).is_err());
            assert_eq!(
                read(&store.dir.join("state.json"), STATE_LIMIT).unwrap(),
                before
            );
            store = reopen(store);
            assert_eq!(store.boot().unwrap().1, 0);
            assert_eq!(store.state.release_floor, 1);
        }
    }
    stage(&mut store, &fixture).unwrap();
}

#[test]
fn update_corrupt_state_never_reprovisions_or_selects_a_guess() {
    let fixture = RepositoryFixture::new();
    let (_parent, store) = setup(&fixture);
    let dir = store.dir.clone();
    drop(store);
    fs::write(dir.join("state.json"), b"truncated").unwrap();
    assert!(Store::open(&dir).is_err());
    fs::remove_file(dir.join("state.json")).unwrap();
    assert!(Store::open(&dir).is_err());
    assert!(Store::provision(
        &dir,
        &fixture.root,
        &digest(&fixture.root),
        b"initial",
        1,
        0
    )
    .is_err());
}

#[test]
fn update_malformed_nested_cache_and_image_fields_fail_closed() {
    for field in 0..7 {
        let fixture = RepositoryFixture::new();
        let (_parent, store) = setup(&fixture);
        let mut state = store.state.clone();
        if field < 5 {
            state.metadata[field] = Some(b"broken".to_vec());
        } else if field == 5 {
            state.stable.sha256 = "bad".into();
        } else {
            state.stable.length = IMAGE_LIMIT + 1;
        }
        let dir = store.dir.clone();
        drop(store);
        fs::write(dir.join("state.json"), serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(Store::open(&dir).is_err(), "nested field {field}");
    }
}

#[test]
fn update_missing_clock_floor_with_cached_roles_fails_closed() {
    let fixture = RepositoryFixture::new();
    let (_parent, store) = setup(&fixture);
    // The initial out-of-band root has not sampled time yet.
    let mut store = reopen(store);
    assert!(store.state.metadata[4].is_none());
    stage(&mut store, &fixture).unwrap();
    store.recover().unwrap();
    let dir = store.dir.clone();
    let trusted = read(&dir.join("state.json"), STATE_LIMIT).unwrap();
    let mut damaged = store.state.clone();
    damaged.metadata[4] = None;
    drop(store);
    let bytes = serde_json::to_vec(&damaged).unwrap();
    fs::write(dir.join("state.json"), &bytes).unwrap();
    assert!(Store::open(&dir)
        .err()
        .unwrap()
        .contains("missing metadata clock checkpoint"));
    assert_eq!(read(&dir.join("state.json"), STATE_LIMIT).unwrap(), bytes);
    // An independently retained trusted checkpoint restores availability;
    // reopening the damaged store itself must not invent a replacement floor.
    fs::write(dir.join("state.json"), trusted).unwrap();
    let mut store = Store::open(&dir).unwrap();
    assert_eq!(store.boot().unwrap().1, 0);
    assert_eq!(store.state.release_floor, 1);
}

#[test]
fn update_inconsistent_phase_tokens_and_confirmed_floor_fail_closed() {
    for phase in [
        Phase::Verified,
        Phase::Installed,
        Phase::Pending,
        Phase::Attempted,
    ] {
        for attempt in [0, 1, u64::MAX] {
            let fixture = RepositoryFixture::new();
            let (_parent, mut store) = setup(&fixture);
            stage(&mut store, &fixture).unwrap();
            let candidate = store.state.candidate.as_mut().unwrap();
            candidate.phase = phase;
            candidate.attempt = attempt;
            let valid = phase != Phase::Attempted && attempt == 0;
            let dir = store.dir.clone();
            fs::write(
                dir.join("state.json"),
                serde_json::to_vec(&store.state).unwrap(),
            )
            .unwrap();
            drop(store);
            assert_eq!(Store::open(&dir).is_ok(), valid, "{phase:?}, {attempt}");
        }
    }
    let fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    store.state.floor_hash = digest(b"different confirmed image");
    let dir = store.dir.clone();
    fs::write(
        dir.join("state.json"),
        serde_json::to_vec(&store.state).unwrap(),
    )
    .unwrap();
    drop(store);
    assert!(Store::open(&dir).is_err());
}

#[test]
fn update_reopen_reclaims_only_reserved_preparations_with_a_directory_budget() {
    let fixture = RepositoryFixture::new();
    let (_parent, store) = setup(&fixture);
    fs::write(store.dir.join(".prepare-interrupted"), b"partial").unwrap();
    fs::write(store.dir.join("operator-note"), b"keep").unwrap();
    let store = reopen(store);
    assert!(!store.dir.join(".prepare-interrupted").exists());
    assert_eq!(fs::read(store.dir.join("operator-note")).unwrap(), b"keep");
    for i in 0..33 {
        fs::write(store.dir.join(format!("excess-{i}")), []).unwrap();
    }
    let dir = store.dir.clone();
    drop(store);
    assert!(Store::open(&dir).is_err());
    for i in 0..33 {
        fs::remove_file(dir.join(format!("excess-{i}"))).unwrap();
    }
    assert!(Store::open(&dir).is_ok());
}

#[test]
fn update_stored_bytes_are_rechecked_before_install_boot_and_confirmation() {
    for phase in 0..4 {
        let fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        stage(&mut store, &fixture).unwrap();
        if phase == 0 {
            fs::write(store.dir.join("download.img"), b"tampered").unwrap();
            assert!(store.install().is_err());
        } else {
            store.install().unwrap();
            if phase == 1 {
                fs::write(store.dir.join("slot1.img"), b"tampered").unwrap();
                assert!(store.activate().is_err());
            } else {
                store.activate().unwrap();
                if phase == 2 {
                    fs::write(store.dir.join("slot1.img"), b"tampered").unwrap();
                    assert!(store.boot().is_err());
                } else {
                    let (_, attempt) = store.boot().unwrap();
                    fs::write(store.dir.join("slot1.img"), b"tampered").unwrap();
                    assert!(store.confirm(attempt).is_err());
                }
            }
        }
        store.recover().unwrap();
        assert_eq!(store.boot().unwrap().1, 0);
    }
}

#[test]
fn update_every_publication_interruption_preserves_confirmed_image_and_recovery() {
    // Each operation is repeated against a new actual filesystem store. Include
    // both sides of every write/sync/rename boundary, not only phase transitions.
    let mut interruptions = 0;
    let mut controls = 0;
    for operation in 0..7 {
        for boundary in 0..=36 {
            let fixture = RepositoryFixture::new();
            let (_parent, mut store) = setup(&fixture);
            if operation >= 1 {
                stage(&mut store, &fixture).unwrap();
            }
            if operation >= 2 {
                store.install().unwrap();
            }
            if operation >= 3 {
                store.activate().unwrap();
            }
            let attempt = if operation >= 4 {
                store.boot().unwrap().1
            } else {
                0
            };
            store.fault = Fault {
                at: Some(boundary),
                count: 0,
            };
            let result = match operation {
                0 => stage(&mut store, &fixture),
                1 => store.install(),
                2 => store.activate(),
                3 => store.boot().map(|_| ()),
                4 => store.confirm(attempt),
                5 => store.recover(),
                6 => store.boot().map(|_| ()), // failed health -> fallback
                _ => unreachable!(),
            };
            match result {
                Err(message) => {
                    assert!(message.starts_with("injected update interruption"));
                    assert!(store.poisoned);
                    assert!(store.install().is_err());
                    interruptions += 1;
                }
                Ok(()) => controls += 1,
            }
            let mut store = reopen(store);
            assert_eq!(
                read(&store.dir.join("slot0.img"), IMAGE_LIMIT).unwrap(),
                b"confirmed initial image"
            );
            assert!(store.state.stable.release <= 1);
            if operation >= 1 {
                assert_eq!(store.state.release_floor, 1);
            }
            store.recover().unwrap();
            assert!(store.state.candidate.is_none());
            assert!(!store.dir.join("download.img").exists());
            assert_eq!(store.boot().unwrap().1, 0);
        }
    }
    assert_eq!((interruptions, controls), (87, 172));
}

#[test]
fn update_final_confirmation_and_recovery_cleanup_interruptions_reopen_at_exhaustion() {
    for healthy in [true, false] {
        for boundary in 6..9 {
            let fixture = RepositoryFixture::new();
            let (_parent, mut store) = setup(&fixture);
            store.state.sequence = u64::MAX - 6;
            stage(&mut store, &fixture).unwrap();
            store.install().unwrap();
            store.activate().unwrap();
            let (_, attempt) = store.boot().unwrap();
            store.fault = Fault {
                at: Some(boundary),
                count: 0,
            };
            let result = if healthy {
                store.confirm(attempt)
            } else {
                store.recover()
            };
            assert!(result
                .unwrap_err()
                .starts_with("injected update interruption"));
            assert_eq!(store.state.sequence, u64::MAX);
            assert!(store.poisoned);
            assert!(store.boot().is_err());
            let mut store = reopen(store);
            assert!(!store.dir.join("download.img").exists());
            assert!(store.state.candidate.is_none());
            assert_eq!(store.state.release_floor, 1);
            assert_eq!(store.state.stable.release, u64::from(healthy));
            assert_eq!(store.boot().unwrap().1, 0);
            store = reopen(store);
            assert_eq!(store.boot().unwrap().1, 0);
        }
    }
}

#[test]
fn update_last_sequence_budget_completes_health_or_fallback_and_keeps_boot_available() {
    for healthy in [true, false] {
        let fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        store.state.sequence = u64::MAX - 6;
        stage(&mut store, &fixture).unwrap();
        store.install().unwrap();
        store.activate().unwrap();
        let (_, attempt) = store.boot().unwrap();
        assert_eq!(store.state.sequence, u64::MAX - 1);
        if healthy {
            store.confirm(attempt).unwrap();
        } else {
            assert_eq!(store.boot().unwrap().1, 0);
        }
        let mut store = reopen(store);
        assert_eq!(store.state.sequence, u64::MAX);
        assert!(store.state.candidate.is_none());
        assert!(!store.dir.join("download.img").exists());
        let (path, token) = store.boot().unwrap();
        assert_eq!(token, 0);
        let expected: &[u8] = if healthy {
            &fixture.payload
        } else {
            b"confirmed initial image"
        };
        assert_eq!(read(&path, IMAGE_LIMIT).unwrap(), expected);
        assert_eq!(store.state.release_floor, 1);
        assert!(stage(&mut store, &fixture).is_err());
        assert!(store.recover().is_err());
        assert!(store.confirm(attempt).is_err());
        fs::write(path, b"corrupt").unwrap();
        assert!(store.boot().is_err());
    }
}

#[test]
fn update_forward_steps_reserve_completion_before_mutating() {
    for operation in 0..4 {
        let fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        if operation >= 1 {
            stage(&mut store, &fixture).unwrap();
        }
        if operation >= 2 {
            store.install().unwrap();
        }
        if operation >= 3 {
            store.activate().unwrap();
        }
        let required = [6, 4, 3, 2][operation];
        store.state.sequence = u64::MAX - (required - 1);
        let before = serde_json::to_vec(&store.state).unwrap();
        fs::write(store.dir.join("state.json"), &before).unwrap();
        let result = match operation {
            0 => stage(&mut store, &fixture),
            1 => store.install(),
            2 => store.activate(),
            3 => store.boot().map(|_| ()),
            _ => unreachable!(),
        };
        assert!(result.unwrap_err().contains("sequence capacity"));
        assert_eq!(
            read(&store.dir.join("state.json"), STATE_LIMIT).unwrap(),
            before
        );
        let mut store = reopen(store);
        store.recover().unwrap();
        assert!(store.state.candidate.is_none());
        assert!(!store.dir.join("download.img").exists());
        assert_eq!(store.boot().unwrap().1, 0);
    }
}

#[test]
fn update_legacy_exhausted_candidates_never_boot_or_bypass_poisoning() {
    for attempted in [false, true] {
        let fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        stage(&mut store, &fixture).unwrap();
        store.install().unwrap();
        store.activate().unwrap();
        if attempted {
            store.boot().unwrap();
        }
        store.state.sequence = u64::MAX;
        if attempted {
            store.state.candidate.as_mut().unwrap().attempt = u64::MAX;
        }
        let before = serde_json::to_vec(&store.state).unwrap();
        fs::write(store.dir.join("state.json"), &before).unwrap();
        let mut store = reopen(store);
        assert_eq!(store.boot().unwrap(), (store.dir.join("slot0.img"), 0));
        assert_eq!(
            read(&store.dir.join("state.json"), STATE_LIMIT).unwrap(),
            before
        );
        assert!(store
            .confirm(store.state.candidate.as_ref().unwrap().attempt)
            .is_err());
        store.poisoned = true;
        assert!(store.boot().is_err());
    }
}

#[test]
fn update_slot_reuse_and_attempt_exhaustion_do_not_overwrite_confirmed_image() {
    let mut fixture = RepositoryFixture::new();
    let (_parent, mut store) = setup(&fixture);
    for release in 1..=3 {
        fixture.version = release;
        fixture.release = release;
        fixture.payload = vec![release as u8; 1024];
        fixture.publish();
        stage(&mut store, &fixture).unwrap();
        store.install().unwrap();
        store.activate().unwrap();
        let (_, attempt) = store.boot().unwrap();
        store.confirm(attempt).unwrap();
        store = reopen(store);
        assert_eq!(store.state.stable.slot, release as u8 % 2);
        assert_eq!(store.state.stable.release, release);
    }
    store.state.sequence = u64::MAX;
    let before = read(&store.dir.join("state.json"), STATE_LIMIT).unwrap();
    assert!(store.recover().is_err());
    assert_eq!(
        read(&store.dir.join("state.json"), STATE_LIMIT).unwrap(),
        before
    );
}

#[test]
fn update_interrupted_refresh_replaces_only_published_role_floors() {
    for (boundary, published) in [(10, 1), (16, 2), (22, 3)] {
        let mut fixture = RepositoryFixture::new();
        let (_parent, mut store) = setup(&fixture);
        stage(&mut store, &fixture).unwrap();
        store.recover().unwrap();
        fixture.version = 3;
        fixture.publish();
        store.fault = Fault {
            at: Some(boundary),
            count: 0,
        };
        assert!(stage(&mut store, &fixture).is_err());
        let mut store = reopen(store);
        for index in 1..=3 {
            let role: serde_json::Value =
                serde_json::from_slice(store.state.metadata[index].as_ref().unwrap()).unwrap();
            assert_eq!(
                role["signed"]["version"],
                if index <= published { 3 } else { 1 }
            );
        }
        fixture.version = 2;
        fixture.publish();
        assert!(stage(&mut store, &fixture).is_err());
        assert!(store.state.candidate.is_none());
        assert!(!store.dir.join("download.img").exists());
    }
}

fn boot_image(release: u64) -> Vec<u8> {
    use bootloader::kernel_elf::KERNEL_BASE;
    let mut kernel = vec![0u8; 4097];
    kernel[..9].copy_from_slice(b"\x7fELF\x02\x01\x01\0\0");
    for (offset, value) in [
        (16, 2u16),
        (18, 62),
        (20, 1),
        (52, 64),
        (54, 56),
        (56, 1),
        (64, 1),
        (68, 5),
    ] {
        kernel[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (24, KERNEL_BASE),
        (32, 64),
        (72, 4096),
        (80, KERNEL_BASE),
        (88, KERNEL_BASE),
        (96, 1),
        (104, 1),
        (112, 4096),
    ] {
        kernel[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let archive = b"GRD1\x02\0\0\0\x08\0\x04\0\0\0INIT.ELF\x7fELF\x09\0\x04\0\0\0SHELL.ELF\x7fELF";
    envelope::pack(&kernel, archive, release).unwrap()
}

#[test]
fn update_boot_envelope_binds_signed_release_and_validates_block_ranges() {
    let mut fixture = RepositoryFixture::new();
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("store");
    let initial = boot_image(1);
    let provision = |image: &[u8]| {
        Store::provision(
            &path,
            &fixture.root,
            &digest(&fixture.root),
            image,
            envelope::ABI,
            1,
        )
    };
    assert!(provision(&initial[..initial.len() - 1]).is_err());
    assert!(!path.exists());
    let mut store = provision(&initial).unwrap();
    for i in [
        0,
        8,
        16,
        24,
        28,
        32,
        512,
        4609,
        4613,
        4619,
        initial.len() - 1,
    ] {
        let mut corrupt = initial.clone();
        corrupt[i] ^= 255;
        assert!(envelope::admit(&corrupt, 1).is_none(), "{i}");
    }
    assert!(envelope::admit(&vec![0; IMAGE_LIMIT + 512], 1).is_none());
    assert!(envelope::pack(&initial, &vec![0; IMAGE_LIMIT], 1).is_none());
    fixture.abi = envelope::ABI;
    fixture.release = 2;
    fixture.payload = initial;
    fixture.publish();
    assert!(stage(&mut store, &fixture)
        .unwrap_err()
        .contains("envelope"));
    assert!(!path.join("download.img").exists());
    assert_eq!(store.state.release_floor, 1);
    fixture.version += 1;
    fixture.payload = boot_image(2);
    fixture.publish();
    stage(&mut store, &fixture).unwrap();
    store.install().unwrap();
    store.activate().unwrap();
    store.recover().unwrap();
    assert!(!path.join("download.img").exists());
}

fn pending_store(parent: &Path, images: [Vec<u8>; 2]) -> Store {
    let [stable, trial] = images;
    let mut fixture = RepositoryFixture::new();
    fixture.abi = envelope::ABI;
    fixture.release = 2;
    fixture.payload = trial;
    fixture.publish();
    let mut store = Store::provision(
        &parent.join("store"),
        &fixture.root,
        &digest(&fixture.root),
        &stable,
        envelope::ABI,
        1,
    )
    .unwrap();
    stage(&mut store, &fixture).unwrap();
    store.install().unwrap();
    store.activate().unwrap();
    store
}

#[test]
fn update_export_interruption_keeps_only_complete_handoffs() {
    for boundary in 0..=21 {
        let parent = tempfile::tempdir().unwrap();
        let dest = parent.path().join("esp");
        let mut store = pending_store(parent.path(), [boot_image(1), boot_image(2)]);
        store.fault = Fault {
            at: Some(boundary),
            count: 0,
        };
        let result = store.export(&dest);
        assert_eq!(result.is_ok(), boundary == 21);
        let mut store = reopen(store);
        assert_eq!(dest.exists(), boundary >= 19);
        assert!(fs::read_dir(parent.path()).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".genos-esp-")));
        if dest.exists() {
            let record = read(&dest.join("SELECT.BIN"), bootloader::selection::SIZE).unwrap();
            let expected = bootloader::selection::prepare(
                store.state.sequence,
                [(1, &boot_image(1)), (2, &boot_image(2))],
            )
            .unwrap();
            assert_eq!(record, expected);
            assert_eq!(fs::read(dest.join("STABLE.IMG")).unwrap(), boot_image(1));
            assert_eq!(fs::read(dest.join("TRIAL.IMG")).unwrap(), boot_image(2));
            assert!(store.export(&parent.path().join("duplicate")).is_err());
        }
        store.recover().unwrap();
        assert_eq!(store.boot().unwrap().1, 0);
    }
}

#[test]
fn update_esp_decision_rechecks_authority_images_and_persistence() {
    use bootloader::selection::{self, Choice, Record};
    for health in [false, true] {
        for boundary in 0..=3 {
            let parent = tempfile::tempdir().unwrap();
            let dest = parent.path().join("esp");
            let mut store = pending_store(parent.path(), [boot_image(1), boot_image(2)]);
            assert!(store.export(parent.path()).is_err());
            let token = store.export(&dest).unwrap();
            let path = dest.join("SELECT.BIN");
            let record = || -> Record { fs::read(&path).unwrap().try_into().unwrap() };
            let load = |trial| Some(boot_image(if trial { 2 } else { 1 }));
            assert!(store.decide(&dest, Some(token)).is_err());
            let mut attempted = record();
            assert_eq!(
                selection::select(&record(), load, |i, b| {
                    attempted[i * 512..(i + 1) * 512].copy_from_slice(b);
                    Ok(())
                })
                .unwrap()
                .0,
                Choice::Trial
            );
            fs::write(&path, attempted).unwrap();
            assert!(store.decide(&dest, Some(token - 1)).is_err());
            let decision = health.then_some(token);
            let image = dest.join(if health { "TRIAL.IMG" } else { "STABLE.IMG" });
            fs::write(&image, b"corrupt").unwrap();
            assert!(store.decide(&dest, decision).is_err());
            assert_eq!(record(), attempted);
            fs::write(&image, load(health).unwrap()).unwrap();
            store.fault = Fault {
                at: Some(boundary),
                count: 0,
            };
            assert_eq!(store.decide(&dest, decision).is_ok(), boundary == 3);
            let mut store = reopen(store);
            if boundary == 0 {
                store.decide(&dest, decision).unwrap();
            }
            assert!(store.decide(&dest, decision).is_err());
            assert_eq!(
                selection::select(&record(), load, |_, _| panic!())
                    .unwrap()
                    .0,
                if health {
                    Choice::Confirmed
                } else {
                    Choice::Stable
                }
            );
            if health {
                store.confirm(token).unwrap();
            } else {
                store.recover().unwrap();
            }
            assert!(!store.dir.join("download.img").exists());
        }
    }
}

/// The guest harness supplies a fresh private directory and release artifacts.
/// Normal host runs exercise the same signed handoff with bounded test images.
#[test]
fn update_guest_export_fixture() {
    let parent = tempfile::tempdir().unwrap();
    let (root, images) = if let Some(dir) = std::env::var_os("GENOS_AB_TEST_DIR") {
        let dir = PathBuf::from(dir);
        let kernel = read(&dir.join("kernel"), IMAGE_LIMIT).unwrap();
        let archive = read(&dir.join("initrd"), IMAGE_LIMIT).unwrap();
        (
            dir,
            [1, 2].map(|r| envelope::pack(&kernel, &archive, r).unwrap()),
        )
    } else {
        (parent.path().to_path_buf(), [boot_image(1), boot_image(2)])
    };
    let mut store = pending_store(&root, images);
    let token = store.export(&root.join("esp")).unwrap();
    assert_eq!(token, store.state.sequence);
}
