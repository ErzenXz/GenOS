//! Offline namespace manifests. These are comparison inputs, never selection
//! authority or an importer. The independent GFS2 decoder supplies legacy data.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

use crate::{inspect_filesystem_bytes, storage_transfer};

const LIMIT: u64 = 384 * 1024;
const MAX_ENTRIES: usize = 1024;
const MAX_PATH: usize = 255;
const MAX_FILE: u64 = 1024 * 1024;
const MAX_DATA: u64 = 32 * 1024 * 1024;
const HEADER: &str = "GENOS-NAMESPACE 1\npolicy=ascii-ci-v1\nmetadata=absent\nfeatures=0\n";

#[derive(Clone, Debug, Eq, PartialEq)]
struct Entry {
    path: String,
    directory: bool,
    length: u64,
    hash: String,
}

#[derive(Debug, Eq, PartialEq)]
struct Manifest(Vec<Entry>);

// Corruption detection only. Payload identities below use SHA-256; neither
// checksum authenticates the offline operator, source image or manifest.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

fn payload_hash(bytes: &[u8]) -> Result<String, String> {
    // Python is already a required xtask host tool. Feed bounded binary data on
    // stdin, not a shell command, argument, temporary file or host extraction.
    let mut child = Command::new("python3")
        .args([
            "-c",
            "import hashlib,sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let written = child
        .stdin
        .take()
        .ok_or("hash input unavailable")?
        .write_all(bytes);
    // Reap even if the hasher refused input; no child survives an ordinary error.
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    written.map_err(|error| error.to_string())?;
    let hash = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let hash = hash.trim();
    if !output.status.success() || !valid_hash(hash) {
        return Err("payload hasher failed".into());
    }
    Ok(hash.into())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

impl Manifest {
    fn validate(&self) -> Result<(), String> {
        if self.0.len() > MAX_ENTRIES {
            return Err("manifest entry budget exceeded".into());
        }
        let mut total = 0u64;
        for (index, entry) in self.0.iter().enumerate() {
            let path = &entry.path;
            if !path.starts_with("/USER/")
                || path.len() > MAX_PATH
                || path[1..].split('/').any(|part| {
                    part.is_empty()
                        || matches!(part, "." | "..")
                        || !part.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                        })
                })
                || self.0[..index]
                    .iter()
                    .any(|prior| prior.path.eq_ignore_ascii_case(path))
            {
                return Err("manifest path is invalid or duplicated".into());
            }
            let parent = path.rsplit_once('/').unwrap().0;
            if parent != "/USER"
                && !self.0[..index]
                    .iter()
                    .any(|prior| prior.directory && prior.path.eq_ignore_ascii_case(parent))
            {
                return Err("manifest parent is absent or out of order".into());
            }
            if (entry.directory && (entry.length != 0 || entry.hash != "-"))
                || (!entry.directory && !valid_hash(&entry.hash))
                || entry.length > MAX_FILE
            {
                return Err("manifest kind, hash or file budget is invalid".into());
            }
            total = total
                .checked_add(entry.length)
                .filter(|total| *total <= MAX_DATA)
                .ok_or("manifest aggregate data budget exceeded")?;
        }
        Ok(())
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut body = format!("{HEADER}{}\n", self.0.len());
        for entry in &self.0 {
            body.push_str(&format!(
                "{} {} {} {}\n",
                if entry.directory { "D" } else { "F" },
                entry.length,
                entry.hash,
                entry.path
            ));
        }
        let bytes = format!("{body}{:016x}\n", checksum(body.as_bytes())).into_bytes();
        if bytes.len() > LIMIT as usize {
            return Err("manifest byte budget exceeded".into());
        }
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > LIMIT as usize {
            return Err("manifest byte budget exceeded".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let body = text
            .strip_prefix(HEADER)
            .ok_or("unsupported manifest policy/version/metadata/features")?;
        let mut lines = body.split('\n');
        let count: usize = lines
            .next()
            .ok_or("missing entry count")?
            .parse()
            .map_err(|_| "invalid entry count")?;
        if count > MAX_ENTRIES {
            return Err("manifest entry budget exceeded".into());
        }
        let mut entries = Vec::new();
        for _ in 0..count {
            let fields: Vec<_> = lines
                .next()
                .ok_or("truncated manifest")?
                .split(' ')
                .collect();
            if fields.len() != 4 || !matches!(fields[0], "F" | "D") {
                return Err("invalid manifest entry".into());
            }
            entries.push(Entry {
                path: fields[3].into(),
                directory: fields[0] == "D",
                length: fields[1].parse().map_err(|_| "invalid entry length")?,
                hash: fields[2].into(),
            });
        }
        let manifest = Self(entries);
        // Canonical re-encoding checks the checksum, exact line count, numeric
        // spelling, trailing bytes and policy as well as namespace semantics.
        if manifest.encode()? != bytes {
            return Err("manifest checksum or canonical encoding mismatch".into());
        }
        Ok(manifest)
    }

    fn from_image(image: &Path) -> Result<Self, String> {
        let bytes = storage_transfer::read_image(image)?;
        let report = inspect_filesystem_bytes(&bytes)?;
        let slot = report
            .valid_slots
            .iter()
            .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)))
            .ok_or("no recovered snapshot")?;
        let entries = slot
            .entries
            .iter()
            .map(|entry| {
                Ok(Entry {
                    path: entry.path.clone(),
                    directory: entry.directory,
                    length: entry.data.len() as u64,
                    hash: if entry.directory {
                        "-".into()
                    } else {
                        payload_hash(&entry.data)?
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let manifest = Self(entries);
        manifest.validate()?;
        Ok(manifest)
    }

    fn downgrade_refusals(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if self.0.is_empty() {
            errors.push("namespace: GFS2 v3 cannot encode an empty snapshot".into());
        }
        for (index, entry) in self.0.iter().enumerate() {
            if index >= 30 {
                errors.push(format!("{}: exceeds 30 persistent entries", entry.path));
            }
            if entry.path.len() > 64 {
                errors.push(format!("{}: path exceeds 64 bytes", entry.path));
            }
            if entry.length > 512 {
                errors.push(format!("{}: file exceeds 512 bytes", entry.path));
            }
        }
        errors
    }
}

fn read_manifest(path: &Path) -> Result<Vec<u8>, String> {
    // Offline trusted ownership is still required across metadata/open/read.
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("manifest requires a regular file (no symlink)".into());
    }
    let input = File::open(path).map_err(|error| error.to_string())?;
    if !input
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("manifest requires a regular file".into());
    }
    let mut bytes = Vec::new();
    input
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Manifest::decode(&bytes)?;
    Ok(bytes)
}

pub(super) fn export(image: &Path, destination: &Path) -> Result<(), String> {
    let bytes = Manifest::from_image(image)?.encode()?;
    storage_transfer::publish_checked(destination, &bytes, read_manifest, &mut |_| Ok(()))?;
    println!("namespace manifest published: {}", destination.display());
    Ok(())
}

pub(super) fn verify(image: &Path, path: &Path) -> Result<(), String> {
    let expected = Manifest::decode(&read_manifest(path)?)?;
    if Manifest::from_image(image)? != expected {
        return Err(
            "recovered namespace differs from manifest (path/kind/order/length/hash)".into(),
        );
    }
    println!("namespace manifest matches recovered GFS2 image");
    Ok(())
}

pub(super) fn check_downgrade(path: &Path) -> Result<(), String> {
    let manifest = Manifest::decode(&read_manifest(path)?)?;
    let refusals = manifest.downgrade_refusals();
    if !refusals.is_empty() {
        return Err(format!("GFS2 downgrade refused:\n{}", refusals.join("\n")));
    }
    println!("namespace fits GFS2 v3 bounds; no conversion or activation performed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{snapshot_checksum, PARTITION_START_LBA, SLOT_BYTES, SLOT_OFFSETS};
    use std::{
        env,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "genos-manifest-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let f = Self(path);
            fs::write(f.path("source"), storage_transfer::tests::image()).unwrap();
            f
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        fn no_temporary(&self) {
            assert!(!fs::read_dir(&self.0).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".genos-transfer-")));
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn file(path: &str, length: u64) -> Entry {
        Entry {
            path: path.into(),
            directory: false,
            length,
            hash: "a".repeat(64),
        }
    }

    fn signed(body: &str) -> Vec<u8> {
        format!("{body}{:016x}\n", checksum(body.as_bytes())).into_bytes()
    }

    #[test]
    fn manifest_records_every_recovered_entry_without_inventing_metadata() {
        let f = Fixture::new();
        let source = fs::read(f.path("source")).unwrap();
        let m = Manifest::from_image(&f.path("source")).unwrap();
        assert_eq!(m.0.len(), 3);
        assert_eq!(
            m.0[0],
            Entry {
                path: "/USER/Dir".into(),
                directory: true,
                length: 0,
                hash: "-".into()
            }
        );
        assert_eq!(m.0[1].path, "/USER/Dir/Mixed.bin");
        assert_eq!(m.0[1].length, 6);
        assert_eq!(m.0[1].hash, payload_hash(b"\0new\xff\n").unwrap());
        assert_eq!(m.0[2].length, 0);
        assert_eq!(
            m.0[2].hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            payload_hash(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            payload_hash(&[0, 255, 10, 13]).unwrap(),
            "f474676c75e488e84e18f37502e7fc3e7b8850471fae5251290ff6cc4c8843bc"
        );
        export(&f.path("source"), &f.path("manifest")).unwrap();
        verify(&f.path("source"), &f.path("manifest")).unwrap();
        check_downgrade(&f.path("manifest")).unwrap();
        assert_eq!(
            Manifest::decode(&read_manifest(&f.path("manifest")).unwrap()).unwrap(),
            m
        );
        assert_eq!(fs::read(f.path("source")).unwrap(), source);
        f.no_temporary();
    }

    #[test]
    fn verification_detects_payload_path_kind_length_and_order_changes() {
        let f = Fixture::new();
        let original = Manifest::from_image(&f.path("source")).unwrap();
        for field in 0..5 {
            let mut m = Manifest(original.0.clone());
            match field {
                0 => m.0[1].hash = "0".repeat(64),
                1 => m.0[1].path.push('x'),
                2 => {
                    m.0[2].directory = true;
                    m.0[2].hash = "-".into();
                }
                3 => m.0[1].length += 1,
                4 => m.0.swap(1, 2),
                _ => unreachable!(),
            }
            fs::write(f.path("manifest"), m.encode().unwrap()).unwrap();
            assert!(verify(&f.path("source"), &f.path("manifest"))
                .unwrap_err()
                .contains("differs"));
        }
        // Different image bytes with the same recovered namespace match. An
        // inactive slot/generation is not a namespace identity or acknowledgement.
        fs::write(f.path("manifest"), original.encode().unwrap()).unwrap();
        let mut source = fs::read(f.path("source")).unwrap();
        let start = (PARTITION_START_LBA + SLOT_OFFSETS[0]) * 512;
        source[start] = 0;
        fs::write(f.path("degraded"), &source).unwrap();
        verify(&f.path("degraded"), &f.path("manifest")).unwrap();
        // Maximum generations and ties choose slot zero like the guest.
        source = fs::read(f.path("source")).unwrap();
        for offset in SLOT_OFFSETS {
            let start = (PARTITION_START_LBA + offset) * 512;
            source[start + 8..start + 16].copy_from_slice(&u64::MAX.to_le_bytes());
            let sum = snapshot_checksum(&source[start..start + SLOT_BYTES]);
            source[start + 20..start + 24].copy_from_slice(&sum.to_le_bytes());
        }
        fs::write(f.path("max"), source).unwrap();
        assert!(verify(&f.path("max"), &f.path("manifest")).is_err());
    }

    #[test]
    fn parser_rejects_every_truncation_and_corrupted_byte_and_unknown_policy() {
        let bytes = Manifest(vec![file("/USER/a", 3)]).encode().unwrap();
        for length in 0..bytes.len() {
            assert!(
                Manifest::decode(&bytes[..length]).is_err(),
                "length {length}"
            );
        }
        for index in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[index] ^= 1;
            assert!(Manifest::decode(&bad).is_err(), "byte {index}");
        }
        for (from, to) in [
            ("NAMESPACE 1", "NAMESPACE 2"),
            ("ascii-ci-v1", "unicode-v1"),
            ("metadata=absent", "metadata=posix"),
            ("features=0", "features=1"),
            ("F 3", "L 3"),
            ("F 3", "F 03"),
        ] {
            let body = String::from_utf8(bytes[..bytes.len() - 17].to_vec())
                .unwrap()
                .replace(from, to);
            assert!(Manifest::decode(&signed(&body)).is_err(), "{to}");
        }
        let mut trailing = bytes.clone();
        trailing.push(b'\n');
        assert!(Manifest::decode(&trailing).is_err());
        assert!(Manifest::decode(&vec![0; LIMIT as usize + 1]).is_err());
    }

    #[test]
    fn namespace_validation_refuses_ambiguous_or_incomplete_paths_and_bad_hashes() {
        for path in [
            "",
            "/USER",
            "/user/A",
            "/TMP/A",
            "/USER/A B",
            "/USER/é",
            "/USER/..",
            "/USER//A",
            "/USER/A/",
            "/USER/MISSING/A",
        ] {
            assert!(Manifest(vec![file(path, 0)]).encode().is_err(), "{path}");
        }
        let mut entries = vec![file("/USER/A", 0), file("/USER/a", 1)];
        assert!(Manifest(entries.clone()).encode().is_err());
        entries[1].path = "/USER/A/B".into();
        assert!(Manifest(entries).encode().is_err()); // File cannot be a parent.
        for hash in ["-".into(), "A".repeat(64), "g".repeat(64), "0".repeat(63)] {
            let mut entry = file("/USER/A", 0);
            entry.hash = hash;
            assert!(Manifest(vec![entry]).encode().is_err());
        }
        let mut entry = file("/USER/A", 1);
        entry.directory = true;
        assert!(Manifest(vec![entry]).encode().is_err());
    }

    #[test]
    fn manifest_budgets_accept_exact_limits_refuse_exhaustion_and_allow_reuse() {
        let mut entries: Vec<_> = (0..MAX_ENTRIES)
            .map(|n| file(&format!("/USER/F{n}"), 0))
            .collect();
        entries[0].path = format!("/USER/{}", "A".repeat(MAX_PATH - 6));
        for entry in entries.iter_mut().take(32) {
            entry.length = MAX_FILE;
        }
        let mut m = Manifest(entries);
        let at_limit = m.encode().unwrap();
        assert_eq!(Manifest::decode(&at_limit).unwrap(), m);
        m.0.push(file("/USER/EXTRA", 0));
        assert!(m.encode().is_err());
        m.0.pop();
        m.0[0].path.push('A');
        assert!(m.encode().is_err());
        m.0[0].path.pop();
        m.0[0].length += 1;
        assert!(m.encode().is_err());
        m.0[0].length -= 1;
        m.0[32].length = 1;
        assert!(m.encode().is_err());
        m.0[32].length = 0;
        assert_eq!(m.encode().unwrap(), at_limit);
    }

    #[test]
    fn downgrade_reports_all_unrepresentable_entries_and_all_reasons_without_conversion() {
        let f = Fixture::new();
        let mut entries: Vec<_> = (0..32).map(|n| file(&format!("/USER/F{n}"), 512)).collect();
        entries[0].length = 513;
        entries[1].path = format!("/USER/{}", "L".repeat(59)); // 65 bytes.
        entries[31].path = format!("/USER/{}", "Z".repeat(59));
        entries[31].length = MAX_FILE;
        let m = Manifest(entries);
        m.validate().unwrap();
        let errors = m.downgrade_refusals();
        assert_eq!(errors.len(), 6);
        for index in [0, 1, 30, 31] {
            assert!(errors.iter().any(|e| e.starts_with(&m.0[index].path)));
        }
        let bytes = m.encode().unwrap();
        fs::write(f.path("manifest"), &bytes).unwrap();
        let source = fs::read(f.path("source")).unwrap();
        let error = check_downgrade(&f.path("manifest")).unwrap_err();
        for refusal in errors {
            assert!(error.contains(&refusal));
        }
        assert_eq!(fs::read(f.path("manifest")).unwrap(), bytes);
        assert_eq!(fs::read(f.path("source")).unwrap(), source);
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 2);
        assert_eq!(Manifest(Vec::new()).downgrade_refusals().len(), 1);
        assert!(
            Manifest((0..30).map(|n| file(&format!("/USER/F{n}"), 512)).collect())
                .downgrade_refusals()
                .is_empty()
        );
    }

    #[test]
    fn publication_faults_leave_absence_or_complete_manifest_and_cleanup() {
        use storage_transfer::Point::*;
        for (index, fault) in [
            Created,
            HalfWritten,
            Written,
            Synced,
            Verified,
            Published,
            Unlinked,
            DirectorySynced,
        ]
        .iter()
        .enumerate()
        {
            let f = Fixture::new();
            let bytes = Manifest(vec![file("/USER/A", 1)]).encode().unwrap();
            let path = f.path("manifest");
            let error =
                storage_transfer::publish_checked(&path, &bytes, read_manifest, &mut |point| {
                    if point == *fault {
                        Err("injected I/O failure".into())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
            assert_eq!(error.contains("acknowledgement uncertain"), index >= 5);
            if index < 5 {
                assert!(!path.exists());
            } else {
                assert_eq!(read_manifest(&path).unwrap(), bytes);
                fs::remove_file(&path).unwrap();
            }
            f.no_temporary();
            storage_transfer::publish_checked(&path, &bytes, read_manifest, &mut |_| Ok(()))
                .unwrap();
            assert_eq!(read_manifest(&path).unwrap(), bytes);
            f.no_temporary();
        }
    }

    #[test]
    fn export_preserves_existing_destination_and_refuses_invalid_source_without_clutter() {
        let f = Fixture::new();
        fs::write(f.path("manifest"), b"other owner").unwrap();
        assert!(export(&f.path("source"), &f.path("manifest")).is_err());
        assert_eq!(fs::read(f.path("manifest")).unwrap(), b"other owner");
        fs::write(f.path("bad"), b"not an image").unwrap();
        assert!(export(&f.path("bad"), &f.path("new")).is_err());
        assert!(!f.path("new").exists());
        f.no_temporary();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(f.path("source"), f.path("link")).unwrap();
            assert!(read_manifest(&f.path("link")).is_err());
            assert!(Command::new("mkfifo")
                .arg(f.path("fifo"))
                .status()
                .unwrap()
                .success());
            assert!(read_manifest(&f.path("fifo")).is_err());
        }
        assert!(read_manifest(&f.path("missing")).is_err());
    }
    const POINTS: [storage_transfer::Point; 8] = {
        use storage_transfer::Point::*;
        [
            Created,
            HalfWritten,
            Written,
            Synced,
            Verified,
            Published,
            Unlinked,
            DirectorySynced,
        ]
    };

    #[test]
    fn interrupted_manifest_child() {
        let Some(root) = env::var_os("GENOS_MANIFEST_CHILD") else {
            return;
        };
        let index: usize = env::var("GENOS_MANIFEST_POINT").unwrap().parse().unwrap();
        let name = env::var("GENOS_MANIFEST_NAME").unwrap();
        let bytes = Manifest(vec![file("/USER/A", 1)]).encode().unwrap();
        storage_transfer::publish_checked(
            &PathBuf::from(root).join(name),
            &bytes,
            read_manifest,
            &mut |point| {
                if point == POINTS[index] {
                    std::process::exit(73);
                }
                Ok(())
            },
        )
        .unwrap();
        panic!("interruption checkpoint was not reached");
    }

    #[test]
    fn repeated_process_loss_keeps_complete_publications_and_does_not_promote_orphans() {
        for index in 0..POINTS.len() {
            let f = Fixture::new();
            let source = fs::read(f.path("source")).unwrap();
            let expected = Manifest(vec![file("/USER/A", 1)]).encode().unwrap();
            for attempt in 0..2 {
                let name = format!("manifest-{attempt}");
                let output = Command::new(env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "storage_manifest::tests::interrupted_manifest_child",
                    ])
                    .env("GENOS_MANIFEST_CHILD", &f.0)
                    .env("GENOS_MANIFEST_POINT", index.to_string())
                    .env("GENOS_MANIFEST_NAME", &name)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(73));
                if index < 5 {
                    assert!(!f.path(&name).exists());
                } else {
                    assert_eq!(read_manifest(&f.path(&name)).unwrap(), expected);
                }
            }
            let orphans: Vec<_> = fs::read_dir(&f.0)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".genos-transfer-")
                })
                .collect();
            storage_transfer::publish_checked(
                &f.path("retry"),
                &expected,
                read_manifest,
                &mut |_| Ok(()),
            )
            .unwrap();
            assert_eq!(read_manifest(&f.path("retry")).unwrap(), expected);
            for path in orphans {
                assert!(path.exists(), "another process owns the orphan");
            }
            assert_eq!(fs::read(f.path("source")).unwrap(), source);
        }
    }
}
