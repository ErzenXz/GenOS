//! Offline host update laboratory. Only explicit exports enter the UEFI path.
#[path = "update_esp.rs"]
mod esp;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use bootloader::envelope;
use futures::{
    channel::{mpsc, oneshot},
    future::{select, Either},
    stream, StreamExt, TryStreamExt,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tough::{
    schema::{RoleType, Root, Signed, Snapshot, Targets, Timestamp},
    ExpirationEnforcement, Limits, RepositoryLoader, TargetName, Transport, TransportError,
    TransportErrorKind, TransportStream,
};
use url::Url;

const META_LIMIT: usize = 64 * 1024;
const IMAGE_LIMIT: usize = envelope::LIMIT;
const STATE_LIMIT: usize = 2 * 1024 * 1024;
const PROFILE: &str = "genos-x86_64-qemu-v1";
const CACHE: [&str; 5] = [
    "root.json",
    "timestamp.json",
    "snapshot.json",
    "targets.json",
    "latest_known_time.json",
];

type Result<T> = std::result::Result<T, String>;

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() {
        return Err("update input must be a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err("update input exceeds byte budget".into());
    }
    Ok(bytes)
}

/// Cap the transport itself: signed lengths can override tough's metadata limits.
/// Only flat local files are admitted; HTTP and delegated metadata are unsupported.
#[derive(Clone, Debug)]
struct Offline {
    metadata: PathBuf,
    targets: PathBuf,
    barrier: mpsc::UnboundedSender<oneshot::Sender<()>>,
}

#[async_trait::async_trait]
impl Transport for Offline {
    async fn fetch(&self, url: Url) -> std::result::Result<TransportStream, TransportError> {
        let denied = || TransportError::new(TransportErrorKind::Other, url.as_str());
        let path = url.to_file_path().map_err(|_| denied())?;
        let limit = if path.parent() == Some(self.metadata.as_path()) {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(denied)?;
            let role = name
                .split_once('.')
                .filter(|(version, _)| {
                    !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit())
                })
                .map_or(name, |(_, role)| role);
            if ![
                "root.json",
                "timestamp.json",
                "snapshot.json",
                "targets.json",
            ]
            .contains(&role)
            {
                return Err(denied());
            }
            if role == "root.json" {
                // Roots are verified and durably selected by advance_roots.
                // Never let a second, uncheckpointed chain enter the loader.
                return Err(TransportError::new(
                    TransportErrorKind::FileNotFound,
                    url.as_str(),
                ));
            }
            // Pinned tough finishes writing the preceding role (or start
            // time) before this request. Only one request can be outstanding.
            let (resume, wait) = oneshot::channel();
            self.barrier.unbounded_send(resume).map_err(|_| denied())?;
            wait.await.map_err(|_| denied())?;
            META_LIMIT
        } else if path.parent() == Some(self.targets.as_path()) {
            IMAGE_LIMIT
        } else {
            return Err(denied());
        };
        let info = fs::symlink_metadata(&path).map_err(|e| {
            let kind = if e.kind() == std::io::ErrorKind::NotFound {
                TransportErrorKind::FileNotFound
            } else {
                TransportErrorKind::Other
            };
            TransportError::new_with_cause(kind, url.as_str(), e)
        })?;
        if !info.is_file() || info.len() > limit as u64 {
            return Err(denied());
        }
        let bytes = read(&path, limit).map_err(|_| denied())?;
        Ok(Box::pin(stream::iter([Ok(bytes.into())])))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Image {
    slot: u8,
    release: u64,
    length: usize,
    sha256: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
enum Phase {
    Verified,
    Installed,
    Pending,
    Attempted,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Candidate {
    image: Image,
    phase: Phase,
    attempt: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct State {
    format: u32,
    abi: u64,
    sequence: u64,
    release_floor: u64,
    floor_hash: String,
    stable: Image,
    candidate: Option<Candidate>,
    metadata: [Option<Vec<u8>>; 5],
}

fn validate_metadata(metadata: &[Option<Vec<u8>>; 5]) -> Result<Signed<Root>> {
    if metadata.iter().flatten().any(|m| m.len() > META_LIMIT) {
        return Err("metadata checkpoint exceeds byte budget".into());
    }
    // Provisioning has only a root. Every accepted non-root role follows
    // tough's cached time sample; losing that sample must not silently
    // turn the next refresh into a first-time clock observation.
    if metadata[4].is_none() && metadata[1..4].iter().any(Option::is_some) {
        return Err("missing metadata clock checkpoint; offline recovery required".into());
    }
    let root: Signed<Root> =
        serde_json::from_slice(metadata[0].as_ref().ok_or("missing trusted root")?)
            .map_err(error)?;
    root.signed.verify_role(&root).map_err(error)?;
    if let Some(bytes) = &metadata[1] {
        serde_json::from_slice::<Signed<Timestamp>>(bytes).map_err(error)?;
    }
    if let Some(bytes) = &metadata[2] {
        serde_json::from_slice::<Signed<Snapshot>>(bytes).map_err(error)?;
    }
    if let Some(bytes) = &metadata[3] {
        serde_json::from_slice::<Signed<Targets>>(bytes).map_err(error)?;
    }
    if let Some(bytes) = &metadata[4] {
        serde_json::from_slice::<jiff::Timestamp>(bytes).map_err(error)?;
    }
    Ok(root)
}

/// A fault is an interruption immediately before/after an I/O boundary. An error
/// poisons this open session: reopen to reconcile the old or new durable state.
#[derive(Default)]
struct Fault {
    at: Option<usize>,
    count: usize,
}

impl Fault {
    fn step(&mut self) -> Result<()> {
        let current = self.count;
        self.count += 1;
        #[cfg(test)]
        if std::env::var("GENOS_UPDATE_STOP_AT").ok().as_deref()
            == Some(current.to_string().as_str())
        {
            // The subprocess parent kills us while blocked, without unwinding
            // owners or running tempfile destructors. Never compiled into xtask.
            println!("GENOS_UPDATE_STOP {current}");
            std::io::stdout().flush().unwrap();
            std::io::stdin().read_exact(&mut [0]).unwrap();
            panic!("process-stop parent unexpectedly resumed child");
        }
        if self.at == Some(current) {
            Err(format!("injected update interruption {current}"))
        } else {
            Ok(())
        }
    }
}

struct Store {
    dir: PathBuf,
    state: State,
    _lock: File,
    fault: Fault,
    poisoned: bool,
}

impl Drop for Store {
    fn drop(&mut self) {
        // An unrelated concurrent fork can transiently inherit this open file
        // description before exec closes it. Release ownership explicitly, so
        // those copies cannot keep a finished updater's lock alive.
        let _ = self._lock.unlock();
    }
}

impl Store {
    fn lock(dir: &Path) -> Result<File> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("lock"))
            .map_err(error)?;
        lock.try_lock().map_err(|_| "update store busy")?;
        Ok(lock)
    }

    fn provision(
        dir: &Path,
        root: &[u8],
        pin: &str,
        image: &[u8],
        abi: u64,
        release: u64,
    ) -> Result<Self> {
        Self::provision_with_fault(dir, root, pin, image, abi, release, Fault::default())
    }

    fn provision_with_fault(
        dir: &Path,
        root: &[u8],
        pin: &str,
        image: &[u8],
        abi: u64,
        release: u64,
        mut fault: Fault,
    ) -> Result<Self> {
        if digest(root) != pin
            || root.len() > META_LIMIT
            || abi == 0
            || image.is_empty()
            || image.len() > IMAGE_LIMIT
            || (abi == envelope::ABI && envelope::admit(image, release).is_none())
        {
            return Err("root pin/budget or ABI denied".into());
        }
        let parsed: Signed<Root> = serde_json::from_slice(root).map_err(error)?;
        parsed.signed.verify_role(&parsed).map_err(error)?;
        if parsed.signed.version.get() > u64::MAX - 16 {
            return Err("root version exhausted".into());
        }
        // Expiration is checked by tough during refresh; an expired provisioned
        // root may still authorize a valid sequential root rotation per TUF.
        fault.step()?;
        fs::create_dir(dir).map_err(error)?;
        fault.step()?;
        let lock = Self::lock(dir)?;
        let stable = Image {
            slot: 0,
            release,
            length: image.len(),
            sha256: digest(image),
        };
        let mut store = Self {
            dir: dir.into(),
            state: State {
                format: 1,
                abi,
                sequence: 0,
                release_floor: release,
                floor_hash: stable.sha256.clone(),
                stable,
                candidate: None,
                metadata: [Some(root.to_vec()), None, None, None, None],
            },
            _lock: lock,
            fault,
            poisoned: false,
        };
        store.fault.step()?;
        store.atomic("slot0.img", image)?;
        store.commit(store.state.clone())?;
        store.fault.step()?;
        File::open(
            dir.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .and_then(|parent| parent.sync_all())
        .map_err(error)?;
        store.fault.step()?;
        Ok(store)
    }

    fn open(dir: &Path) -> Result<Self> {
        Self::open_with_fault(dir, Fault::default())
    }

    fn open_with_fault(dir: &Path, fault: Fault) -> Result<Self> {
        let lock = Self::lock(dir)?;
        let state: State =
            serde_json::from_slice(&read(&dir.join("state.json"), STATE_LIMIT)?).map_err(error)?;
        let valid_image = |image: &Image| {
            image.length > 0 && image.length <= IMAGE_LIMIT && valid_hash(&image.sha256)
        };
        if state.format != 1
            || state.abi == 0
            || state.stable.slot > 1
            || state.stable.release > state.release_floor
            || (state.stable.release == state.release_floor
                && state.stable.sha256 != state.floor_hash)
            || !valid_image(&state.stable)
            || !valid_hash(&state.floor_hash)
            || state.candidate.as_ref().is_some_and(|c| {
                !valid_image(&c.image)
                    || c.image.slot > 1
                    || c.image.slot == state.stable.slot
                    || c.image.release != state.release_floor
                    || c.image.sha256 != state.floor_hash
                    || c.image.release <= state.stable.release
                    || match c.phase {
                        Phase::Attempted => c.attempt == 0 || c.attempt != state.sequence,
                        _ => c.attempt != 0,
                    }
            })
        {
            return Err("invalid update state; offline recovery required".into());
        }
        validate_metadata(&state.metadata)?;
        let mut store = Self {
            dir: dir.into(),
            state,
            _lock: lock,
            fault,
            poisoned: false,
        };
        store.cleanup_preparations()?;
        if store.state.candidate.is_none() {
            store.cleanup()?;
        }
        Ok(store)
    }

    fn cleanup_preparations(&mut self) -> Result<()> {
        // SIGKILL can leave an unselected preparation file. Only our reserved
        // scratch names are reclaimed, while holding the store's exclusive lock.
        let entries = fs::read_dir(&self.dir)
            .map_err(error)?
            .take(33)
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(error)?;
        if entries.len() > 32 {
            return Err("update directory entry budget exhausted".into());
        }
        // Validate the whole inventory before deleting anything. Caches have
        // no trust authority, including partial files left by the verifier.
        let mut files = Vec::new();
        let mut directories = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(".prepare-") {
                let kind = entry.file_type().map_err(error)?;
                if kind.is_file() {
                    files.push(entry.path());
                } else if kind.is_dir() && name.starts_with(".prepare-cache-") {
                    let cached = fs::read_dir(entry.path())
                        .map_err(error)?
                        .take(CACHE.len() + 1)
                        .collect::<std::io::Result<Vec<_>>>()
                        .map_err(error)?;
                    if cached.len() > CACHE.len() {
                        return Err("metadata cache entry budget exhausted".into());
                    }
                    for cached in cached {
                        let name = cached.file_name();
                        if !CACHE.contains(&name.to_string_lossy().as_ref()) {
                            return Err("unexpected metadata cache file".into());
                        }
                        let info = fs::symlink_metadata(cached.path()).map_err(error)?;
                        if !info.is_file() || info.len() > META_LIMIT as u64 {
                            return Err("invalid metadata cache file or byte budget".into());
                        }
                        files.push(cached.path());
                    }
                    directories.push(entry.path());
                } else {
                    return Err("invalid update preparation file".into());
                }
            }
        }
        for path in files {
            self.fault.step()?;
            fs::remove_file(path).map_err(error)?;
            self.fault.step()?;
        }
        for path in directories {
            self.fault.step()?;
            fs::remove_dir(path).map_err(error)?;
            self.fault.step()?;
        }
        self.fault.step()?;
        File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(error)?;
        self.fault.step()
    }

    fn ready(&self) -> Result<()> {
        if self.poisoned {
            Err("uncertain update outcome; reopen store".into())
        } else if self.state.sequence == u64::MAX {
            Err("update sequence exhausted; offline recovery required".into())
        } else {
            Ok(())
        }
    }

    fn reserve(&self, commits: u64) -> Result<()> {
        self.ready()?;
        if self.state.sequence.checked_add(commits).is_none() {
            return Err("insufficient update sequence capacity; recover confirmed image".into());
        }
        Ok(())
    }

    fn atomic(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.ready()?;
        let result = (|| {
            self.fault.step()?;
            let mut temp = tempfile::Builder::new()
                .prefix(".prepare-")
                .tempfile_in(&self.dir)
                .map_err(error)?;
            // Simulate torn preparation without exposing partial selected data.
            let (first, rest) = bytes.split_at(bytes.len() / 2);
            temp.write_all(first).map_err(error)?;
            self.fault.step()?;
            temp.write_all(rest).map_err(error)?;
            self.fault.step()?;
            temp.as_file().sync_all().map_err(error)?;
            self.fault.step()?;
            fs::rename(temp.path(), self.dir.join(name)).map_err(error)?;
            self.fault.step()?;
            File::open(&self.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(error)?;
            self.fault.step()
        })();
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    fn commit(&mut self, mut next: State) -> Result<()> {
        self.ready()?;
        next.sequence = self
            .state
            .sequence
            .checked_add(1)
            .ok_or("update sequence exhausted")?;
        self.publish(next)
    }

    fn publish(&mut self, next: State) -> Result<()> {
        let bytes = serde_json::to_vec(&next).map_err(error)?;
        if bytes.len() > STATE_LIMIT {
            return Err("update state budget exhausted".into());
        }
        self.atomic("state.json", &bytes)?;
        self.state = next;
        Ok(())
    }

    fn checked_image(&self, image: &Image, name: &str) -> Result<Vec<u8>> {
        let bytes = read(&self.dir.join(name), IMAGE_LIMIT)?;
        if bytes.is_empty() || bytes.len() != image.length || digest(&bytes) != image.sha256 {
            return Err("stored image length/hash mismatch".into());
        }
        if self.state.abi == envelope::ABI && envelope::admit(&bytes, image.release).is_none() {
            return Err("stored boot envelope denied".into());
        }
        Ok(bytes)
    }

    fn checkpoint(&mut self, cache: &Path) -> Result<()> {
        let next = self.cached_state(cache)?;
        self.commit(next)
    }

    fn cached_state(&self, cache: &Path) -> Result<State> {
        let mut next = self.state.clone();
        for (i, name) in CACHE.iter().enumerate() {
            let path = cache.join(name);
            next.metadata[i] = match fs::symlink_metadata(&path) {
                Ok(_) => Some(read(&path, META_LIMIT)?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(error(e)),
            };
        }
        // A disposable cache can contain a truncated write after an I/O error.
        // Never select a checkpoint that the next open would reject.
        let new_root = validate_metadata(&next.metadata)?;
        let old_root = validate_metadata(&self.state.metadata)?;
        // The loader may reserialize the root, but may not advance or replace
        // the one already selected by the durable preflight.
        if serde_json::to_value(&new_root).map_err(error)?
            != serde_json::to_value(&old_root).map_err(error)?
        {
            return Err("root changed outside durable preflight".into());
        }
        for i in 1..CACHE.len() {
            if next.metadata[i].is_none() && (i == 4 || self.state.metadata[i].is_some()) {
                return Err("incomplete metadata checkpoint; previous state retained".into());
            }
        }
        Ok(next)
    }

    fn advance_roots(&mut self, metadata: &Path) -> Result<()> {
        // Match pinned tough 0.24.0 load_root's dual thresholds, exact version
        // succession and intermediate-expiry policy using its reviewed schema
        // verifier. Its private datastore cannot supply a durable write hook.
        let mut root = validate_metadata(&self.state.metadata)?;
        if root.signed.version.get() > u64::MAX - 16 {
            return Err("root version exhausted; offline recovery required".into());
        }
        for _ in 0..16 {
            let version = root.signed.version.get() + 1;
            let path = metadata.join(format!("{version}.root.json"));
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(error(e)),
                Ok(info) if !info.is_file() => return Err("root must be a regular file".into()),
                Ok(_) => (),
            }
            self.reserve(7)?; // root plus the six remaining lifecycle publications
            let bytes = read(&path, META_LIMIT)?;
            let new_root: Signed<Root> = serde_json::from_slice(&bytes).map_err(error)?;
            root.signed.verify_role(&new_root).map_err(error)?;
            new_root.signed.verify_role(&new_root).map_err(error)?;
            if new_root.signed.version.get() != version {
                return Err("root must advance by exactly one version".into());
            }
            let mut next = self.state.clone();
            let now = jiff::Timestamp::now();
            if let Some(bytes) = &next.metadata[4] {
                let previous: jiff::Timestamp = serde_json::from_slice(bytes).map_err(error)?;
                if now < previous {
                    return Err("system time stepped backward".into());
                }
            }
            if [RoleType::Timestamp, RoleType::Snapshot]
                .into_iter()
                .any(|role| root.signed.keys(role).ne(new_root.signed.keys(role)))
            {
                next.metadata[1] = None;
                next.metadata[2] = None;
            }
            next.metadata[0] = Some(bytes);
            next.metadata[4] = Some(serde_json::to_vec(&now).map_err(error)?);
            self.commit(next)?;
            root = new_root;
        }
        // Keep the prior 16-advance bound, including retained progress on error.
        Err("root update work budget exhausted; retry from selected root".into())
    }

    async fn stage(&mut self, metadata: &Path, targets: &Path) -> Result<()> {
        // Trust checkpoint, verified candidate, install, activate, attempt and
        // confirmation must all fit. A failed refresh can consume its checkpoint
        // without admitting a candidate; a retry checks the budget again.
        self.reserve(6)?;
        if self.state.candidate.is_some() {
            return Err("candidate slot occupied".into());
        }
        self.advance_roots(metadata)?;
        let (barrier, mut requests) = mpsc::unbounded();
        let transport = Offline {
            barrier,
            metadata: metadata.canonicalize().map_err(error)?,
            targets: targets.canonicalize().map_err(error)?,
        };
        let cache = tempfile::Builder::new()
            .prefix(".prepare-cache-")
            .tempdir_in(&self.dir)
            .map_err(error)?;
        for (name, bytes) in CACHE.iter().zip(&self.state.metadata) {
            if let Some(bytes) = bytes {
                fs::write(cache.path().join(name), bytes).map_err(error)?;
            }
        }
        let root = self.state.metadata[0].clone().ok_or("missing root")?;
        let parsed: Signed<Root> = serde_json::from_slice(&root).map_err(error)?;
        if parsed.signed.version.get() > u64::MAX - 16 {
            return Err("root version exhausted; offline recovery required".into());
        }
        let load = RepositoryLoader::new(
            &root,
            Url::from_directory_path(&transport.metadata).map_err(|_| "metadata URL")?,
            Url::from_directory_path(&transport.targets).map_err(|_| "targets URL")?,
        )
        .transport(transport)
        .datastore(cache.path())
        .expiration_enforcement(ExpirationEnforcement::Safe)
        .limits(Limits {
            max_root_size: META_LIMIT as u64,
            max_targets_size: META_LIMIT as u64,
            max_timestamp_size: META_LIMIT as u64,
            max_snapshot_size: META_LIMIT as u64,
            max_root_updates: 1,
        })
        .load();
        futures::pin_mut!(load);
        // Substeps share the refresh sequence. No candidate or health
        // token exists during refresh. Only the final checkpoint consumes
        // the reserved lifecycle increment, even at exact capacity.
        let mut completed = 0;
        let repository = loop {
            match select(&mut load, requests.next()).await {
                Either::Left((result, _)) => break result,
                Either::Right((Some(resume), _)) if completed < 3 => {
                    let next = self.cached_state(cache.path())?;
                    if next.metadata[completed].is_none() {
                        return Err("missing prior role checkpoint".into());
                    }
                    self.publish(next)?;
                    completed += 1;
                    resume.send(()).map_err(|_| "loader cancelled")?;
                }
                Either::Right(_) => return Err("unexpected metadata request".into()),
            }
        };
        // Retain checkpointable root/role/time advances on refresh failure.
        // An unusable cache must not replace previously selected trust.
        if let Err(
            e @ (tough::error::Error::DatastoreInit { .. }
            | tough::error::Error::DatastoreCreate { .. }
            | tough::error::Error::DatastoreOpen { .. }
            | tough::error::Error::DatastoreRemove { .. }
            | tough::error::Error::DatastoreSerialize { .. }),
        ) = &repository
        {
            // This cache has no trustworthy completion boundary. Keep the
            // previous selected checkpoint rather than lowering any floor.
            return Err(error(e));
        }
        self.checkpoint(cache.path())?;
        let repository = repository.map_err(error)?;
        if repository.targets().signed.delegations.is_some() {
            return Err("delegated update targets unsupported".into());
        }
        let name = TargetName::new("genos.img").map_err(error)?;
        let target = repository
            .targets()
            .signed
            .targets
            .get(&name)
            .ok_or("missing genos.img")?;
        let release = target
            .custom
            .get("release")
            .and_then(|v| v.as_u64())
            .ok_or("release required")?;
        let abi = target
            .custom
            .get("abi")
            .and_then(|v| v.as_u64())
            .ok_or("ABI required")?;
        if abi != self.state.abi
            || target
                .custom
                .get("profile")
                .and_then(|value| value.as_str())
                != Some(PROFILE)
            || target.length == 0
            || target.length > IMAGE_LIMIT as u64
            || release <= self.state.stable.release
            || release < self.state.release_floor
        {
            return Err("target compatibility/version/budget denied".into());
        }
        // read_target authenticates at EOF. Never install a prefix of its stream.
        let stream = repository
            .read_target(&name)
            .await
            .map_err(error)?
            .ok_or("target absent")?;
        let bytes = stream
            .try_fold(Vec::new(), |mut bytes, chunk| async move {
                bytes.extend_from_slice(&chunk);
                Ok(bytes)
            })
            .await
            .map_err(error)?;
        if abi == envelope::ABI && envelope::admit(&bytes, release).is_none() {
            return Err("boot envelope denied".into());
        }
        let hash = digest(&bytes);
        if release == self.state.release_floor && hash != self.state.floor_hash {
            return Err("same release changed image".into());
        }
        self.atomic("download.img", &bytes)?;
        let mut next = self.state.clone();
        next.release_floor = release;
        next.floor_hash = hash.clone();
        next.candidate = Some(Candidate {
            image: Image {
                slot: 1 - next.stable.slot,
                release,
                length: bytes.len(),
                sha256: hash,
            },
            phase: Phase::Verified,
            attempt: 0,
        });
        self.commit(next)
    }

    fn install(&mut self) -> Result<()> {
        self.reserve(4)?;
        let mut next = self.state.clone();
        let candidate = next.candidate.as_mut().ok_or("no verified candidate")?;
        if candidate.phase != Phase::Verified {
            return Err("install phase denied".into());
        }
        let bytes = self.checked_image(&candidate.image, "download.img")?;
        self.atomic(&format!("slot{}.img", candidate.image.slot), &bytes)?;
        candidate.phase = Phase::Installed;
        self.commit(next)
    }

    fn activate(&mut self) -> Result<()> {
        self.reserve(3)?;
        let mut next = self.state.clone();
        let candidate = next.candidate.as_mut().ok_or("no installed candidate")?;
        if candidate.phase != Phase::Installed {
            return Err("activation phase denied".into());
        }
        self.checked_image(
            &candidate.image,
            &format!("slot{}.img", candidate.image.slot),
        )?;
        candidate.phase = Phase::Pending;
        self.commit(next)
    }

    /// Persist attempt consumption BEFORE handing the image to a hypothetical
    /// loader. A reset without exact health confirmation selects the old image.
    fn boot(&mut self) -> Result<(PathBuf, u64)> {
        // Exhaustion forbids mutation, not booting a revalidated confirmed
        // image. Never select an unconfirmed image at the exhausted sequence,
        // including stores written by an older tool without reserved capacity.
        if self.state.sequence == u64::MAX && !self.poisoned {
            let name = format!("slot{}.img", self.state.stable.slot);
            self.checked_image(&self.state.stable, &name)?;
            return Ok((self.dir.join(name), 0));
        }
        self.ready()?;
        if let Some(mut candidate) = self.state.candidate.clone() {
            if candidate.phase == Phase::Pending {
                // Leave one publication for confirmation or failed-health
                // recovery after durably consuming this attempt.
                self.reserve(2)?;
                let name = format!("slot{}.img", candidate.image.slot);
                self.checked_image(&candidate.image, &name)?;
                candidate.phase = Phase::Attempted;
                candidate.attempt = self
                    .state
                    .sequence
                    .checked_add(1)
                    .ok_or("attempt exhausted")?;
                let attempt = candidate.attempt;
                let mut next = self.state.clone();
                next.candidate = Some(candidate);
                self.commit(next)?;
                return Ok((self.dir.join(name), attempt));
            }
            if candidate.phase == Phase::Attempted {
                self.recover()?;
            }
        }
        let name = format!("slot{}.img", self.state.stable.slot);
        self.checked_image(&self.state.stable, &name)?;
        Ok((self.dir.join(name), 0))
    }

    fn confirm(&mut self, attempt: u64) -> Result<()> {
        self.ready()?;
        let candidate = self.state.candidate.clone().ok_or("no boot attempt")?;
        if candidate.phase != Phase::Attempted || attempt == 0 || candidate.attempt != attempt {
            return Err("stale or unauthorized health confirmation".into());
        }
        self.checked_image(
            &candidate.image,
            &format!("slot{}.img", candidate.image.slot),
        )?;
        let mut next = self.state.clone();
        next.stable = candidate.image;
        next.candidate = None;
        self.commit(next)?;
        self.cleanup()
    }

    /// Host store write authority is the recovery authority in this laboratory.
    /// Recovery selects only the last confirmed image; floors are never lowered.
    fn recover(&mut self) -> Result<()> {
        self.ready()?;
        self.checked_image(
            &self.state.stable,
            &format!("slot{}.img", self.state.stable.slot),
        )?;
        let mut next = self.state.clone();
        next.candidate = None;
        self.commit(next)?;
        self.cleanup()
    }

    fn cleanup(&mut self) -> Result<()> {
        let result = (|| {
            self.fault.step()?;
            match fs::remove_file(self.dir.join("download.img")) {
                Ok(()) => {
                    self.fault.step()?;
                    File::open(&self.dir)
                        .and_then(|dir| dir.sync_all())
                        .map_err(error)?;
                    self.fault.step()
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(error(e)),
            }
        })();
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let usage = "usage: cargo xtask update pack OUTPUT KERNEL INITRD RELEASE | provision STORE ROOT ROOT_SHA256 INITIAL_IMAGE ABI RELEASE | export STORE NEW_DIR | esp-confirm STORE DIR ATTEMPT | esp-recover STORE DIR | stage STORE METADATA_DIR TARGETS_DIR | install/activate/boot/recover/status STORE | confirm STORE ATTEMPT";
    if args.len() < 2 {
        return Err(usage.into());
    }
    let dir = Path::new(&args[1]);
    if args[0] == "pack" && args.len() == 5 {
        let image = envelope::pack(
            &read(Path::new(&args[2]), IMAGE_LIMIT)?,
            &read(Path::new(&args[3]), IMAGE_LIMIT)?,
            args[4].parse().map_err(error)?,
        )
        .ok_or("invalid boot payload")?;
        let mut file = tempfile::NamedTempFile::new_in(dir.parent().unwrap_or(Path::new(".")))
            .map_err(error)?;
        file.write_all(&image).map_err(error)?;
        file.as_file().sync_all().map_err(error)?;
        file.persist_noclobber(dir).map_err(error)?;
        println!("abi={} sha256={}", envelope::ABI, digest(&image));
        return Ok(());
    }
    if args[0] == "provision" && args.len() == 7 {
        Store::provision(
            dir,
            &read(Path::new(&args[2]), META_LIMIT)?,
            &args[3],
            &read(Path::new(&args[4]), IMAGE_LIMIT)?,
            args[5].parse().map_err(error)?,
            args[6].parse().map_err(error)?,
        )?;
        return Ok(());
    }
    let mut store = Store::open(dir)?;
    match (args[0].as_str(), args.len()) {
        ("stage", 4) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(error)?
            .block_on(store.stage(Path::new(&args[2]), Path::new(&args[3]))),
        ("export", 3) => {
            let token = store.export(Path::new(&args[2]))?;
            println!("ESP attempt={token}");
            Ok(())
        }
        ("esp-confirm", 4) => {
            store.decide(Path::new(&args[2]), Some(args[3].parse().map_err(error)?))
        }
        ("esp-recover", 3) => store.decide(Path::new(&args[2]), None),
        ("install", 2) => store.install(),
        ("activate", 2) => store.activate(),
        ("boot", 2) => {
            let (path, attempt) = store.boot()?;
            println!("host model selection={} attempt={attempt}", path.display());
            Ok(())
        }
        ("confirm", 3) => store.confirm(args[2].parse().map_err(error)?),
        ("recover", 2) => store.recover(),
        ("status", 2) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&store.state).map_err(error)?
            );
            Ok(())
        }
        _ => Err(usage.into()),
    }
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "update_threshold_tests.rs"]
mod threshold_tests;

#[cfg(test)]
#[path = "update_crash_tests.rs"]
mod crash_tests;
