use super::*;
use crate::storage_transfer::Point;
use std::{env, process::Command};

const POINTS: [Point; 8] = [
    Point::Created,
    Point::HalfWritten,
    Point::Written,
    Point::Synced,
    Point::Verified,
    Point::Published,
    Point::Unlinked,
    Point::DirectorySynced,
];

fn source_image() -> Vec<u8> {
    // Both complete legacy slots fit in 145 sectors. The CLI additionally
    // exercises the normal 8 MiB source size; avoid hashing its empty tail in
    // each byte-corruption and callback-failure unit schedule.
    let mut bytes = storage_transfer::tests::image();
    bytes.truncate(145 * 512);
    bytes[458..462].copy_from_slice(&81u32.to_le_bytes());
    bytes
}

#[test]
fn real_import_preserves_binary_empty_directory_and_retained_manifest() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    let mut candidate = build_candidate(&source, &entries).unwrap();
    let before = candidate.clone();
    verify_bytes(&source, &entries, &mut candidate).unwrap();
    assert_eq!(before, candidate, "read-only verification wrote media");
    assert!(
        crate::valid_genos_partition(&candidate).is_err(),
        "legacy kernel must not select candidate"
    );
    let manifest = validate_entries(&entries).unwrap();
    assert_eq!(
        &candidate[MANIFEST_OFFSET..MANIFEST_OFFSET + manifest.len()],
        manifest
    );
    assert_eq!(entries[1].data, b"\0new\xff\n");
}

#[test]
fn envelope_version_features_geometry_manifest_source_and_partial_images_fail_closed() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    let candidate = build_candidate(&source, &entries).unwrap();
    let envelope = header(&source, &validate_entries(&entries).unwrap()).unwrap();
    // Every envelope byte is checked, including version/features/hash fields.
    for index in (HEADER_OFFSET..HEADER_OFFSET + envelope.len())
        .chain(MANIFEST_OFFSET..MANIFEST_OFFSET + validate_entries(&entries).unwrap().len())
        .chain([
            0,
            450,
            454,
            458,
            462,
            510,
            HEADER_OFFSET - 1,
            MANIFEST_OFFSET - 1,
            VOLUME_OFFSET - 1,
        ])
    {
        let mut damaged = candidate.clone();
        damaged[index] ^= 1;
        assert!(
            verify_bytes(&source, &entries, &mut damaged).is_err(),
            "accepted byte {index}"
        );
    }
    for len in [
        0,
        511,
        HEADER_OFFSET,
        MANIFEST_OFFSET,
        VOLUME_OFFSET,
        IMAGE_BYTES - 1,
    ] {
        assert!(verify_bytes(&source, &entries, &mut candidate[..len].to_vec()).is_err());
    }
    let mut longer = candidate.clone();
    longer.push(0);
    assert!(verify_bytes(&source, &entries, &mut longer).is_err());
    let mut changed_source = source.clone();
    changed_source[0] ^= 1;
    assert!(verify_bytes(&changed_source, &entries, &mut candidate.clone()).is_err());
    let mut broken = candidate.clone();
    broken[VOLUME_OFFSET..VOLUME_OFFSET + 8192].fill(0);
    assert!(verify_bytes(&source, &entries, &mut broken).is_err());
}

fn file(path: &str, data: Vec<u8>) -> InspectedEntry {
    InspectedEntry {
        path: path.into(),
        directory: false,
        data,
    }
}

#[test]
fn importer_refuses_unsupported_names_metadata_depth_file_and_namespace_quotas_before_writes() {
    for entries in [
        vec![file("/USER/a", vec![]), file("/USER/A", vec![])],
        vec![file("/USER/missing/a", vec![])],
        vec![file("/USER/a b", vec![])],
        vec![file("/USER/a", vec![0; (1 << 20) + 1])],
        vec![file(&format!("/USER/{}", "x".repeat(250)), vec![])],
        (0..1025)
            .map(|n| file(&format!("/USER/{n}"), vec![]))
            .collect(),
        vec![InspectedEntry {
            path: "/USER/D".into(),
            directory: true,
            data: vec![1],
        }],
        vec![
            InspectedEntry {
                path: "/USER/D".into(),
                directory: true,
                data: vec![],
            },
            file("/USER/d/a", vec![]),
        ],
    ] {
        assert!(validate_entries(&entries).is_err());
    }
    let entries: Vec<_> = (0..1024)
        .map(|n| file(&format!("/USER/{n}"), vec![]))
        .collect();
    assert!(validate_entries(&entries).is_err()); // /USER reserves one entry.
    assert!(validate_entries(&entries[..1023]).is_ok());
    let mut deep = Vec::new();
    for n in 1..=32 {
        deep.push(InspectedEntry {
            path: format!("/USER/{}", vec!["a"; n].join("/")),
            directory: true,
            data: vec![],
        });
    }
    assert!(validate_entries(&deep).is_err()); // /USER counts toward depth 32.
    let over_total: Vec<_> = (0..33)
        .map(|n| file(&format!("/USER/{n}"), vec![0; 1 << 20]))
        .collect();
    assert!(validate_entries(&over_total).is_err());
}

#[test]
fn target_full_volume_and_each_before_after_sector_failure_leave_source_reusable() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    let mut bytes = vec![0xff; IMAGE_BYTES];
    let commands = populate(
        &entries,
        Disk {
            bytes: &mut bytes,
            commands: 0,
            fail: None,
        },
        VOLUME_SECTORS,
    )
    .unwrap();
    for at in 0..commands {
        for after in [false, true] {
            let mut broken = vec![0xff; IMAGE_BYTES];
            assert!(
                populate(
                    &entries,
                    Disk {
                        bytes: &mut broken,
                        commands: 0,
                        fail: Some((at, after))
                    },
                    VOLUME_SECTORS
                )
                .is_err(),
                "command {at} after={after}"
            );
        }
    }
    // A valid but tiny geometry fills while importing a large file; no partial
    // candidate is returned/published and another fresh import still succeeds.
    let entries = vec![file("/USER/full", vec![0x42; 1024 * 1024])];
    assert!(populate(
        &entries,
        Disk {
            bytes: &mut bytes,
            commands: 0,
            fail: None
        },
        64
    )
    .is_err());
    let entries = source_entries(&source).unwrap();
    assert!(build_candidate(&source, &entries).is_ok());
    println!(
        "STORAGE_IMPORT_SECTOR_FAILURES_OK schedules={} full-volume=refused retry=passed",
        commands * 2
    );
}

#[test]
fn readback_detects_extra_entry_payload_kind_and_spelling_mismatches() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    for variant in 0..4 {
        let mut candidate = build_candidate(&source, &entries).unwrap();
        let disk = Disk {
            bytes: &mut candidate,
            commands: 0,
            fail: None,
        };
        let mut adapter =
            BlockAdapter::new(disk, (VOLUME_OFFSET / 512) as u32, VOLUME_SECTORS, false).unwrap();
        let mut storage = std::pin::pin!(Storage::new());
        {
            let mut provider = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
            match variant {
                0 => {
                    provider
                        .open(
                            OWNER,
                            provider_path("/USER/extra").unwrap(),
                            OpenMode::CreateNew,
                        )
                        .unwrap();
                }
                1 => {
                    let id = provider
                        .open(
                            OWNER,
                            provider_path(&entries[1].path).unwrap(),
                            OpenMode::ReadWrite,
                        )
                        .unwrap();
                    provider.write_at(OWNER, id, 0, b"bad").unwrap();
                }
                2 => {
                    provider
                        .remove(provider_path(&entries[2].path).unwrap())
                        .unwrap();
                    provider
                        .mkdir(provider_path(&entries[2].path).unwrap())
                        .unwrap();
                }
                _ => {
                    provider
                        .remove(provider_path(&entries[2].path).unwrap())
                        .unwrap();
                    let (parent, name) = entries[2].path.rsplit_once('/').unwrap();
                    provider
                        .open(
                            OWNER,
                            provider_path(&format!("{parent}/{}", name.to_ascii_lowercase()))
                                .unwrap(),
                            OpenMode::CreateNew,
                        )
                        .unwrap();
                }
            }
        }
        assert!(verify_bytes(&source, &entries, &mut candidate).is_err());
    }
}

#[test]
fn importer_child_process_cut() {
    let Ok(directory) = env::var("GENOS_IMPORT_CUT_DIRECTORY") else {
        return;
    };
    let at: usize = env::var("GENOS_IMPORT_CUT_POINT").unwrap().parse().unwrap();
    let directory = Path::new(&directory);
    let source = fs::read(directory.join("source")).unwrap();
    let entries = source_entries(&source).unwrap();
    let bytes = build_candidate(&source, &entries).unwrap();
    publish(
        &directory.join("candidate"),
        &source,
        &entries,
        &bytes,
        |point| {
            if point == POINTS[at] {
                std::process::exit(73);
            }
            Ok(())
        },
    )
    .unwrap();
    panic!("child missed checkpoint");
}

#[test]
fn all_publication_errors_and_repeated_process_cuts_preserve_absent_or_complete_result() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    let bytes = build_candidate(&source, &entries).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    for (index, point) in POINTS.iter().enumerate() {
        let directory = temporary.path().join(index.to_string());
        fs::create_dir(&directory).unwrap();
        let destination = directory.join("candidate");
        assert!(publish(&destination, &source, &entries, &bytes, |at| {
            if at == *point {
                Err("injected".into())
            } else {
                Ok(())
            }
        })
        .is_err());
        assert_eq!(destination.exists(), index >= 5);
        if destination.exists() {
            assert_eq!(fs::read(&destination).unwrap(), bytes);
            fs::remove_file(&destination).unwrap();
        }
        assert_eq!(
            fs::read_dir(&directory).unwrap().count(),
            0,
            "ordinary error leaked temporary"
        );
        fs::write(directory.join("source"), &source).unwrap();
        for _ in 0..2 {
            let status = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage_import::tests::importer_child_process_cut",
                    "--nocapture",
                ])
                .env("GENOS_IMPORT_CUT_DIRECTORY", &directory)
                .env("GENOS_IMPORT_CUT_POINT", index.to_string())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73));
            assert_eq!(destination.exists(), index >= 5);
            if destination.exists() {
                verify(&directory.join("source"), &destination).unwrap();
                fs::remove_file(&destination).unwrap();
            }
        }
        assert_eq!(fs::read(directory.join("source")).unwrap(), source);
        migrate(&directory.join("source"), &destination).unwrap();
        assert!(migrate(&directory.join("source"), &destination).is_err());
        verify(&directory.join("source"), &destination).unwrap();
    }
}

#[test]
fn repeated_read_only_recovery_failures_never_mutate_and_fresh_retry_succeeds() {
    let source = source_image();
    let entries = source_entries(&source).unwrap();
    let original = build_candidate(&source, &entries).unwrap();
    let mut candidate = original.clone();
    let (commands, extracted) = verify_with(&source, &entries, &mut candidate, None).unwrap();
    assert_eq!(extracted, entries);
    for at in 0..commands {
        for after in [false, true] {
            for _ in 0..2 {
                assert!(
                    verify_with(&source, &entries, &mut candidate, Some((at, after))).is_err(),
                    "read command {at} after={after}"
                );
                assert_eq!(
                    candidate, original,
                    "failed read-only recovery modified media"
                );
            }
        }
    }
    verify_bytes(&source, &entries, &mut candidate).unwrap();
    assert_eq!(candidate, original);
    println!(
        "STORAGE_IMPORT_RECOVERY_FAILURES_OK schedules={} repeat=2 unchanged=true retry=passed",
        commands * 2
    );
}

#[test]
fn downgrade_extracts_provider_bytes_and_refuses_corruption_or_v3_exhaustion() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name| temp.path().join(name);
    let source = source_image();
    fs::write(path("source"), &source).unwrap();
    storage_conversion::convert(&path("source"), &path("extended"), true).unwrap();
    migrate(&path("extended"), &path("candidate")).unwrap();
    let candidate = fs::read(path("candidate")).unwrap();
    assert!(candidate[HEADER_OFFSET..].starts_with(b"GENOS-MIGRATION 1\nsource=GFS2-4\n"));
    downgrade(&path("extended"), &path("candidate"), &path("result")).unwrap();
    let recovered = storage_conversion::selected(&fs::read(path("result")).unwrap()).unwrap();
    assert_eq!(recovered.version, 3);
    assert_eq!(recovered.entries, source_entries(&source).unwrap());
    assert!(downgrade(&path("source"), &path("candidate"), &path("wrong")).is_err());
    assert!(!path("wrong").exists());
    let mut damaged = candidate.clone();
    damaged[VOLUME_OFFSET..].fill(0);
    fs::write(path("damaged"), damaged).unwrap();
    assert!(downgrade(&path("extended"), &path("damaged"), &path("wrong")).is_err());
    assert!(!path("wrong").exists());
    assert_eq!(fs::read(path("candidate")).unwrap(), candidate);
    let mut slot = storage_conversion::selected(&source).unwrap();
    slot.entries[1].data = vec![0x93; 1 << 20];
    slot.entries[2].data = vec![0x7e; 1 << 20];
    storage_conversion::publish(&slot, &path("full"), true, &mut |_| Ok(())).unwrap();
    migrate(&path("full"), &path("imported")).unwrap();
    let error = downgrade(&path("full"), &path("imported"), &path("lossy")).unwrap_err();
    assert!(
        error.contains("17 KiB") && error.matches("8192").count() == 2,
        "{error}"
    );
    assert!(!path("lossy").exists());
    verify(&path("full"), &path("imported")).unwrap();
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 7);
}
