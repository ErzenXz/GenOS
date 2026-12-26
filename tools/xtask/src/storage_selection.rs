//! Offline GFS2 recovery selection, not a cross-format importer. A published
//! record is the only authority; interrupted preparation files are never read.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{reference_vm, storage_conversion::selected, storage_transfer};

const RECORD_LIMIT: u64 = 8500;
const PATH_LIMIT: usize = 4096;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Eq, PartialEq)]
struct Record {
    versions: (u8, u8),
    revision: u64,
    source: PathBuf,
    source_hash: String,
    candidate: PathBuf,
    candidate_hash: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Point {
    Created,
    HalfWritten,
    Written,
    Synced,
    Verified,
    Published,
    Unlinked,
    DirectorySynced,
}

pub(super) fn select(source: &Path, candidate: &Path, selection: &Path) -> Result<(), String> {
    select_with(source, candidate, selection, |_| Ok(()))
}

pub(super) fn resolve(selection: &Path) -> Result<PathBuf, String> {
    let record = read_record(selection)?;
    record.validate()?;
    Ok(record.candidate)
}

fn path_text(path: &Path) -> Result<&str, String> {
    let text = path.to_str().ok_or("selection path is not UTF-8")?;
    if !path.is_absolute()
        || text.is_empty()
        || text.len() > PATH_LIMIT
        || text.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err("selection requires bounded absolute paths without control characters".into());
    }
    Ok(text)
}

// An accidental-corruption check, not authentication. Image identities use SHA256.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

impl Record {
    fn encode(&self) -> Result<Vec<u8>, String> {
        let format = match self.versions {
            (3, 3) => "GENOS-SELECTION 1\nGFS2 3",
            (3, 4) => "GENOS-SELECTION 2\nGFS2 3 4",
            (4, 3) => "GENOS-SELECTION 2\nGFS2 4 3",
            (4, 4) => "GENOS-SELECTION 2\nGFS2 4 4",
            _ => return Err("unsupported GFS2 versions".into()),
        };
        let body = format!(
            "{format}\nfeatures=0\n{}\n{}\n{}\n{}\n{}\n",
            self.revision,
            path_text(&self.source)?,
            self.source_hash,
            path_text(&self.candidate)?,
            self.candidate_hash
        );
        Ok(format!("{body}{:016x}\n", checksum(body.as_bytes())).into_bytes())
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > RECORD_LIMIT as usize {
            return Err("selection record budget exceeded".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let fields: Vec<_> = text.split('\n').collect();
        if fields.len() != 10 || fields[2] != "features=0" || !fields[9].is_empty() {
            return Err("unknown or malformed selection version/format/features".into());
        }
        let body_len = bytes.len().checked_sub(17).ok_or("missing checksum")?;
        if format!("{:016x}", checksum(&bytes[..body_len])) != fields[8] {
            return Err("selection checksum mismatch".into());
        }
        let revision = fields[3]
            .parse::<u64>()
            .map_err(|error| error.to_string())?;
        if revision == 0 || revision.to_string() != fields[3] {
            return Err("invalid selection revision".into());
        }
        let record = Self {
            versions: match (fields[0], fields[1]) {
                ("GENOS-SELECTION 1", "GFS2 3") => (3, 3),
                ("GENOS-SELECTION 2", "GFS2 3 4") => (3, 4),
                ("GENOS-SELECTION 2", "GFS2 4 3") => (4, 3),
                ("GENOS-SELECTION 2", "GFS2 4 4") => (4, 4),
                _ => return Err("unsupported selection version or formats".into()),
            },
            revision,
            source: fields[4].into(),
            source_hash: fields[5].into(),
            candidate: fields[6].into(),
            candidate_hash: fields[7].into(),
        };
        path_text(&record.source)?;
        path_text(&record.candidate)?;
        for hash in [&record.source_hash, &record.candidate_hash] {
            if hash.len() != 64
                || !hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err("invalid selection SHA256".into());
            }
        }
        Ok(record)
    }

    fn validate(&self) -> Result<(), String> {
        let source = storage_transfer::read_image(&self.source)?;
        let candidate = storage_transfer::read_image(&self.candidate)?;
        if reference_vm::sha256(&self.source)? != self.source_hash
            || reference_vm::sha256(&self.candidate)? != self.candidate_hash
        {
            return Err(
                "selection image identity mismatch; preserve and inspect both images".into(),
            );
        }
        if storage_transfer::read_only_bytes(candidate.clone())? != candidate {
            return Err("selection candidate must have a read-only recovery partition".into());
        }
        let source = selected(&source)?;
        let candidate = selected(&candidate)?;
        if (source.version, candidate.version) != self.versions {
            return Err("selection format mismatch".into());
        }
        // Compare every path, kind, length and payload in directory order using
        // the independent host decoder. A hash alone is not a conversion test.
        if source.entries != candidate.entries {
            return Err("selection recovered namespace differs from retained source".into());
        }
        Ok(())
    }
}

fn read_record(path: &Path) -> Result<Record, String> {
    // No FIFO blocking or symlink-following for the activation authority. The
    // directory and images must have exclusive trusted offline ownership.
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("selection must be a regular file, not a symlink or special file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| error.to_string())?
        .take(RECORD_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Record::decode(&bytes)
}

fn temporary(parent: &Path, mut next: impl FnMut() -> u64) -> Result<(PathBuf, File), String> {
    for _ in 0..16 {
        let path = parent.join(format!(
            ".genos-selection-{}-{}",
            std::process::id(),
            next()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("selection temporary-name budget exhausted".into())
}

fn select_with(
    source: &Path,
    candidate: &Path,
    selection: &Path,
    mut checkpoint: impl FnMut(Point) -> Result<(), String>,
) -> Result<(), String> {
    let source = fs::canonicalize(source).map_err(|error| error.to_string())?;
    let candidate = fs::canonicalize(candidate).map_err(|error| error.to_string())?;
    let prior = match fs::symlink_metadata(selection) {
        Ok(_) => {
            let record = read_record(selection)?;
            record.validate()?;
            Some(record)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let record = Record {
        versions: (
            selected(&storage_transfer::read_image(&source)?)?.version,
            selected(&storage_transfer::read_image(&candidate)?)?.version,
        ),
        revision: prior
            .as_ref()
            .map_or(Some(1), |record| record.revision.checked_add(1))
            .ok_or("selection revision exhausted")?,
        source_hash: image_hash(&source)?,
        candidate_hash: image_hash(&candidate)?,
        source,
        candidate,
    };
    if let Some(prior) = &prior {
        if prior.source != record.source || prior.source_hash != record.source_hash {
            return Err("selection update must retain its original source".into());
        }
    }
    record.validate()?;
    let bytes = record.encode()?;
    let parent = selection
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (path, mut file) = temporary(parent, || NEXT_TEMP.fetch_add(1, Ordering::Relaxed))?;
    let mut published = false;
    let result = (|| {
        checkpoint(Point::Created)?;
        let half = bytes.len() / 2;
        file.write_all(&bytes[..half])
            .map_err(|error| error.to_string())?;
        checkpoint(Point::HalfWritten)?;
        file.write_all(&bytes[half..])
            .map_err(|error| error.to_string())?;
        checkpoint(Point::Written)?;
        file.sync_all().map_err(|error| error.to_string())?;
        checkpoint(Point::Synced)?;
        if fs::read(&path).map_err(|error| error.to_string())? != bytes
            || read_record(&path)? != record
        {
            return Err("selection record readback mismatch".into());
        }
        record.validate()?;
        checkpoint(Point::Verified)?;
        if let Some(prior) = &prior {
            // Exclusive offline directory ownership is required. Never replace
            // an unexpected authority discovered during preparation.
            if read_record(selection)? != *prior {
                return Err("selection changed during preparation".into());
            }
            fs::rename(&path, selection).map_err(|error| error.to_string())?;
        } else {
            fs::hard_link(&path, selection).map_err(|error| error.to_string())?;
        }
        published = true;
        checkpoint(Point::Published)?;
        if prior.is_none() {
            fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
        checkpoint(Point::Unlinked)?;
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())?;
        checkpoint(Point::DirectorySynced)
    })();
    drop(file);
    let _ = fs::remove_file(&path);
    result.map_err(|error| {
        if published {
            format!("selection acknowledgement uncertain; resolve before retrying: {error}")
        } else {
            error
        }
    })
}

fn image_hash(path: &Path) -> Result<String, String> {
    storage_transfer::read_image(path)?;
    // Publication may follow an image created outside restore-data. Retain its
    // bytes and name before publishing a record that refers to it.
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| error.to_string())?;
    File::open(path.parent().ok_or("image has no parent")?)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| error.to_string())?;
    reference_vm::sha256(path)
}

#[cfg(test)]
mod tests {
    use super::*;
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

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = env::temp_dir().join(format!(
                "genos-selection-test-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let mut source = storage_transfer::tests::image();
            source.truncate(128 * 1024);
            let sectors = (source.len() / 512 - crate::PARTITION_START_LBA) as u32;
            source[458..462].copy_from_slice(&sectors.to_le_bytes());
            fs::write(root.join("source.img"), &source).unwrap();
            let mut recovery = storage_transfer::read_only_bytes(source).unwrap();
            fs::write(root.join("old.img"), &recovery).unwrap();
            // Equal recovered namespaces, distinct whole-image identities.
            recovery[5119] = 0x49;
            fs::write(root.join("new.img"), &recovery).unwrap();
            Self(root)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        fn select(&self, image: &str) -> Result<(), String> {
            select(
                &self.path("source.img"),
                &self.path(image),
                &self.path("selection"),
            )
        }
        fn no_temporary(&self) {
            assert!(!fs::read_dir(&self.0).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".genos-selection-")));
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn selection_binds_both_images_and_recovered_namespace_without_mutation() {
        let f = Fixture::new();
        let source = fs::read(f.path("source.img")).unwrap();
        let old = fs::read(f.path("old.img")).unwrap();
        f.select("old.img").unwrap();
        assert_eq!(
            resolve(&f.path("selection")).unwrap(),
            fs::canonicalize(f.path("old.img")).unwrap()
        );
        f.select("new.img").unwrap();
        assert_eq!(read_record(&f.path("selection")).unwrap().revision, 2);
        assert_eq!(
            resolve(&f.path("selection")).unwrap(),
            fs::canonicalize(f.path("new.img")).unwrap()
        );
        assert_eq!(fs::read(f.path("source.img")).unwrap(), source);
        assert_eq!(fs::read(f.path("old.img")).unwrap(), old);
        // Downgrade explicitly chooses the retained read-only legacy copy.
        f.select("old.img").unwrap();
        assert_eq!(read_record(&f.path("selection")).unwrap().revision, 3);
        assert!(f.select("source.img").unwrap_err().contains("read-only"));
        f.no_temporary();
    }

    #[test]
    fn record_rejects_truncation_corruption_versions_features_bounds_and_overflow() {
        let f = Fixture::new();
        f.select("old.img").unwrap();
        let path = f.path("selection");
        let bytes = fs::read(&path).unwrap();
        for length in 0..bytes.len() {
            assert!(Record::decode(&bytes[..length]).is_err());
        }
        for index in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[index] ^= 1;
            assert!(Record::decode(&damaged).is_err(), "byte {index}");
        }
        assert!(Record::decode(&vec![0; RECORD_LIMIT as usize + 1]).is_err());
        for (from, to) in [
            ("SELECTION 1", "SELECTION 2"),
            ("GFS2 3", "GFS2 4"),
            ("features=0", "features=1"),
        ] {
            let malformed = String::from_utf8(bytes.clone()).unwrap().replace(from, to);
            assert!(Record::decode(malformed.as_bytes()).is_err());
        }
        for path in ["relative", "/bad\npath", "/bad\0path"] {
            assert!(path_text(Path::new(path)).is_err());
        }
        assert!(path_text(Path::new(&format!("/{}", "a".repeat(PATH_LIMIT)))).is_err());
        let mut record = read_record(&path).unwrap();
        record.revision = u64::MAX;
        fs::write(&path, record.encode().unwrap()).unwrap();
        let exhausted = fs::read(&path).unwrap();
        assert!(f
            .select("new.img")
            .unwrap_err()
            .contains("revision exhausted"));
        assert_eq!(fs::read(&path).unwrap(), exhausted);
        f.no_temporary();
    }

    #[test]
    fn missing_changed_mismatched_and_unknown_images_never_fall_back_or_publish() {
        let f = Fixture::new();
        assert!(resolve(&f.path("selection")).is_err());
        // Reject a valid but logically different image, even with current hashes.
        let mut wrong = fs::read(f.path("old.img")).unwrap();
        for offset in crate::SLOT_OFFSETS {
            let start = (crate::PARTITION_START_LBA + offset) * 512;
            let payload = wrong[start..start + crate::SLOT_BYTES]
                .windows(3)
                .position(|bytes| bytes == b"old" || bytes == b"new")
                .unwrap();
            wrong[start + payload] ^= 1;
            let sum = crate::snapshot_checksum(&wrong[start..start + crate::SLOT_BYTES]);
            wrong[start + 20..start + 24].copy_from_slice(&sum.to_le_bytes());
        }
        fs::write(f.path("wrong.img"), wrong).unwrap();
        assert!(f
            .select("wrong.img")
            .unwrap_err()
            .contains("namespace differs"));
        assert!(!f.path("selection").exists());
        f.select("old.img").unwrap();
        let original = fs::read(f.path("selection")).unwrap();
        for name in ["source.img", "old.img"] {
            let image = fs::read(f.path(name)).unwrap();
            fs::remove_file(f.path(name)).unwrap();
            assert!(resolve(&f.path("selection")).is_err());
            assert!(f.select("new.img").is_err());
            let mut changed = image.clone();
            changed[5119] ^= 1; // Still valid, but no longer the recorded image.
            fs::write(f.path(name), changed).unwrap();
            assert!(resolve(&f.path("selection"))
                .unwrap_err()
                .contains("identity mismatch"));
            fs::write(f.path(name), image).unwrap();
        }
        let mut unknown = fs::read(f.path("new.img")).unwrap();
        for offset in crate::SLOT_OFFSETS {
            unknown[(crate::PARTITION_START_LBA + offset) * 512 + 4] = 4;
        }
        fs::write(f.path("unknown.img"), unknown).unwrap();
        assert!(f.select("unknown.img").is_err());
        fs::write(
            f.path("different-source.img"),
            fs::read(f.path("source.img")).unwrap(),
        )
        .unwrap();
        assert!(select(
            &f.path("different-source.img"),
            &f.path("new.img"),
            &f.path("selection")
        )
        .unwrap_err()
        .contains("original source"));
        assert_eq!(fs::read(f.path("selection")).unwrap(), original);
        f.no_temporary();
    }

    #[test]
    fn injected_failures_preserve_old_or_new_authority_and_cleanup() {
        for replace in [false, true] {
            for (index, fault) in POINTS.iter().enumerate() {
                let f = Fixture::new();
                if replace {
                    f.select("old.img").unwrap();
                }
                let source = fs::read(f.path("source.img")).unwrap();
                let result = select_with(
                    &f.path("source.img"),
                    &f.path("new.img"),
                    &f.path("selection"),
                    |point| {
                        if point == *fault {
                            Err("injected I/O failure".into())
                        } else {
                            Ok(())
                        }
                    },
                );
                assert!(result.is_err());
                assert_eq!(
                    result.unwrap_err().contains("acknowledgement uncertain"),
                    index >= 5
                );
                if index < 5 && !replace {
                    assert!(!f.path("selection").exists());
                } else {
                    assert_eq!(
                        resolve(&f.path("selection")).unwrap(),
                        fs::canonicalize(f.path(if index < 5 { "old.img" } else { "new.img" }))
                            .unwrap()
                    );
                }
                assert_eq!(fs::read(f.path("source.img")).unwrap(), source);
                f.no_temporary();
                f.select("new.img").unwrap();
            }
        }
    }

    #[test]
    fn preparation_races_and_readback_corruption_preserve_other_authority() {
        for replace in [false, true] {
            let f = Fixture::new();
            if replace {
                f.select("old.img").unwrap();
            }
            let selection = f.path("selection");
            assert!(select_with(
                &f.path("source.img"),
                &f.path("new.img"),
                &selection,
                |point| {
                    if point == Point::Verified {
                        fs::write(&selection, b"other owner").unwrap();
                    }
                    Ok(())
                }
            )
            .is_err());
            assert_eq!(fs::read(&selection).unwrap(), b"other owner");
            fs::remove_file(&selection).unwrap();
            assert!(select_with(
                &f.path("source.img"),
                &f.path("new.img"),
                &selection,
                |point| {
                    if point == Point::Synced {
                        let temporary = fs::read_dir(&f.0)
                            .unwrap()
                            .map(|entry| entry.unwrap().path())
                            .find(|path| {
                                path.file_name()
                                    .unwrap()
                                    .to_string_lossy()
                                    .starts_with(".genos-selection-")
                            })
                            .unwrap();
                        fs::write(temporary, b"corrupt").unwrap();
                    }
                    Ok(())
                }
            )
            .is_err());
            assert!(!selection.exists());
            f.no_temporary();
        }
    }

    #[test]
    fn temporary_name_exhaustion_does_not_delete_another_owner() {
        let f = Fixture::new();
        for index in 0..16 {
            fs::write(
                f.path(&format!(".genos-selection-{}-{index}", std::process::id())),
                b"owner",
            )
            .unwrap();
        }
        let mut count = 0;
        assert!(temporary(&f.0, || {
            let result = count;
            count += 1;
            result
        })
        .unwrap_err()
        .contains("budget exhausted"));
        assert_eq!(count, 16);
        for index in 0..16 {
            assert_eq!(
                fs::read(f.path(&format!(".genos-selection-{}-{index}", std::process::id())))
                    .unwrap(),
                b"owner"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn selection_symlinks_and_special_files_are_refused() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        symlink(f.path("source.img"), f.path("selection")).unwrap();
        assert!(f.select("new.img").is_err());
        assert!(resolve(&f.path("selection")).is_err());
        fs::remove_file(f.path("selection")).unwrap();
        assert!(Command::new("mkfifo")
            .arg(f.path("selection"))
            .status()
            .unwrap()
            .success());
        assert!(f.select("new.img").is_err());
        assert!(resolve(&f.path("selection")).is_err());
        // Admission validates the image type before invoking the hash command.
        assert!(select(
            &f.path("selection"),
            &f.path("new.img"),
            &f.path("other-selection")
        )
        .is_err());
        f.no_temporary();
    }

    #[test]
    fn interrupted_selection_child() {
        let Some(root) = env::var_os("GENOS_SELECTION_CHILD") else {
            return;
        };
        let root = Path::new(&root);
        let index: usize = env::var("GENOS_SELECTION_POINT").unwrap().parse().unwrap();
        select_with(
            &root.join("source.img"),
            &root.join("new.img"),
            &root.join("selection"),
            |point| {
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
    fn repeated_process_loss_at_every_checkpoint_recovers_only_published_authority() {
        for replace in [false, true] {
            for index in 0..POINTS.len() {
                let f = Fixture::new();
                if replace {
                    f.select("old.img").unwrap();
                }
                let source = fs::read(f.path("source.img")).unwrap();
                for _ in 0..2 {
                    let status = Command::new(env::current_exe().unwrap())
                        .args([
                            "--exact",
                            "storage_selection::tests::interrupted_selection_child",
                        ])
                        .env("GENOS_SELECTION_CHILD", &f.0)
                        .env("GENOS_SELECTION_POINT", index.to_string())
                        .output()
                        .unwrap()
                        .status;
                    assert_eq!(status.code(), Some(73));
                    if index < 5 && !replace {
                        assert!(resolve(&f.path("selection")).is_err());
                    } else {
                        assert_eq!(
                            resolve(&f.path("selection")).unwrap(),
                            fs::canonicalize(f.path(if index < 5 { "old.img" } else { "new.img" }))
                                .unwrap()
                        );
                    }
                    assert_eq!(fs::read(f.path("source.img")).unwrap(), source);
                }
                // Orphans remain unselected and recovery can publish another
                // complete record without deleting a prior process's files.
                f.select("new.img").unwrap();
                assert_eq!(
                    resolve(&f.path("selection")).unwrap(),
                    fs::canonicalize(f.path("new.img")).unwrap()
                );
            }
        }
    }
}
