//! Offline, separate-image GFS2 -> littlefs conversion. This is not activation.
//! Reopen uses the pinned provider, not an independent littlefs corruption oracle.
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

use kernel::{
    growth_provider::{OpenMode, Path as ProviderPath, Provider, Storage},
    process_handle::ProcessKey,
    storage_device::{BlockAdapter, SectorIo},
};

use crate::{storage_conversion, storage_manifest::Manifest, storage_transfer, InspectedEntry};

const IMAGE_BYTES: usize = 8 * 1024 * 1024;
const PARTITION_LBA: usize = 64;
// Old kernels recognize only 0x7e/0x7f. Never disguise a candidate as GFS2.
const PARTITION_TYPE: u8 = 0x7d;
const HEADER_OFFSET: usize = PARTITION_LBA * 512;
const HEADER_BYTES: usize = 4096;
const MANIFEST_OFFSET: usize = HEADER_OFFSET + HEADER_BYTES;
const MANIFEST_BYTES: usize = 384 * 1024;
const VOLUME_OFFSET: usize = MANIFEST_OFFSET + MANIFEST_BYTES;
const VOLUME_SECTORS: u32 = ((IMAGE_BYTES - VOLUME_OFFSET) / 512) as u32;
const OWNER: ProcessKey = ProcessKey {
    slot: 0,
    incarnation: 1,
};
const PROFILE: &str = "target=littlefs-2.1\npolicy=ascii-ci-v1\nmetadata=absent\nfeatures=0\n";

fn digest(bytes: &[u8]) -> String {
    crate::storage_manifest::payload_hash(bytes)
}

fn provider_path(path: &str) -> Result<ProviderPath, String> {
    ProviderPath::new(path).map_err(|error| format!("unsupported import path {path}: {error:?}"))
}

fn checked<T>(result: Result<T, kernel::growth_provider::Error>) -> Result<T, String> {
    result.map_err(|error| format!("migration provider failed: {error:?}"))
}

fn source_entries(bytes: &[u8]) -> Result<Vec<InspectedEntry>, String> {
    let slot = storage_conversion::selected(bytes)?;
    validate_entries(&slot.entries)?;
    Ok(slot.entries)
}

fn validate_entries(entries: &[InspectedEntry]) -> Result<Vec<u8>, String> {
    // The synthetic /USER directory consumes one non-root provider entry.
    if entries.len() >= kernel::growth_provider::MAX_ENTRIES as usize {
        return Err("import namespace quota includes /USER".into());
    }
    // Validate all quotas, kinds, spelling and parents before candidate writes.
    let manifest = Manifest::from_entries(entries)?.encode()?;
    for (index, entry) in entries.iter().enumerate() {
        provider_path(&entry.path)?;
        let parent = entry.path.rsplit_once('/').ok_or("missing parent")?.0;
        if parent != "/USER"
            && !entries[..index]
                .iter()
                .any(|prior| prior.directory && prior.path == parent)
        {
            // littlefs is case-sensitive. Do not silently rewrite legacy parent
            // spelling or split a case-insensitive directory into two objects.
            return Err(format!(
                "import requires exact parent spelling: {}",
                entry.path
            ));
        }
        if entry.directory && !entry.data.is_empty() {
            return Err("directory payload cannot be imported".into());
        }
    }
    Ok(manifest)
}

fn header(source: &[u8], manifest: &[u8]) -> Result<Vec<u8>, String> {
    let version = storage_conversion::selected(source)?.version;
    let source_hash = digest(source);
    let body = format!("GENOS-MIGRATION 1\nsource=GFS2-{version}\n{PROFILE}source-sha256={source_hash}\nmanifest-bytes={}\nmanifest-sha256={}\nvolume-lba={}\nvolume-sectors={VOLUME_SECTORS}\n", manifest.len(), digest(manifest), VOLUME_OFFSET / 512);
    Ok(format!("{body}checksum={}\n", digest(body.as_bytes())).into_bytes())
}

struct Disk<'a> {
    bytes: &'a mut [u8],
    commands: usize,
    // Deterministic before/after device failures; production has no schedule.
    fail: Option<(usize, bool)>,
}
impl SectorIo for Disk<'_> {
    type Error = ();
    fn read(&mut self, lba: u32, output: &mut [u8; 512]) -> Result<(), ()> {
        let index = self.commands;
        self.commands += 1;
        if self.fail == Some((index, false)) {
            return Err(());
        }
        let start = lba as usize * 512;
        output.copy_from_slice(self.bytes.get(start..start + 512).ok_or(())?);
        if self.fail == Some((index, true)) {
            Err(())
        } else {
            Ok(())
        }
    }
    fn write(&mut self, lba: u32, input: &[u8; 512]) -> Result<(), ()> {
        let index = self.commands;
        self.commands += 1;
        if self.fail == Some((index, false)) {
            return Err(());
        }
        let start = lba as usize * 512;
        self.bytes
            .get_mut(start..start + 512)
            .ok_or(())?
            .copy_from_slice(input);
        if self.fail == Some((index, true)) {
            Err(())
        } else {
            Ok(())
        }
    }
    fn flush(&mut self) -> Result<(), ()> {
        let index = self.commands;
        self.commands += 1;
        if self.fail.is_some_and(|(at, _)| at == index) {
            Err(())
        } else {
            Ok(())
        }
    }
}

fn populate(entries: &[InspectedEntry], mut disk: Disk<'_>, sectors: u32) -> Result<usize, String> {
    let mut adapter = BlockAdapter::new(&mut disk, (VOLUME_OFFSET / 512) as u32, sectors, false)
        .ok_or("invalid migration geometry")?;
    let mut storage = std::pin::pin!(Storage::new());
    checked(Provider::format(storage.as_mut(), &mut adapter))?;
    {
        let mut provider = checked(Provider::mount(storage.as_mut(), &mut adapter))?;
        checked(provider.mkdir(provider_path("/USER")?))?;
        for entry in entries {
            let path = provider_path(&entry.path)?;
            if entry.directory {
                checked(provider.mkdir(path))?;
            } else {
                let id = checked(provider.open(OWNER, path, OpenMode::CreateNew))?;
                let mut offset = 0;
                while offset < entry.data.len() {
                    let count =
                        checked(provider.write_at(OWNER, id, offset, &entry.data[offset..]))?;
                    if count == 0 {
                        return Err("import write made no progress".into());
                    }
                    offset += count;
                }
                checked(provider.close(OWNER, id))?;
            }
        }
        assert_eq!(provider.open_count(), 0);
    }
    // Disposal is no-I/O. Reopen below uses a distinct read-only adapter.
    Ok(disk.commands)
}

fn build_candidate(source: &[u8], entries: &[InspectedEntry]) -> Result<Vec<u8>, String> {
    let manifest = validate_entries(entries)?;
    let mut bytes = vec![0; IMAGE_BYTES];
    bytes[VOLUME_OFFSET..].fill(0xff);
    bytes[450] = PARTITION_TYPE;
    bytes[454..458].copy_from_slice(&(PARTITION_LBA as u32).to_le_bytes());
    bytes[458..462].copy_from_slice(&((IMAGE_BYTES / 512 - PARTITION_LBA) as u32).to_le_bytes());
    bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
    let envelope = header(source, &manifest)?;
    bytes[HEADER_OFFSET..HEADER_OFFSET + envelope.len()].copy_from_slice(&envelope);
    bytes[MANIFEST_OFFSET..MANIFEST_OFFSET + manifest.len()].copy_from_slice(&manifest);
    populate(
        entries,
        Disk {
            bytes: &mut bytes,
            commands: 0,
            fail: None,
        },
        VOLUME_SECTORS,
    )?;
    verify_bytes(source, entries, &mut bytes)?;
    Ok(bytes)
}

fn verify_bytes(source: &[u8], entries: &[InspectedEntry], bytes: &mut [u8]) -> Result<(), String> {
    verify_with(source, entries, bytes, None).map(|_| ())
}

fn verify_with(
    source: &[u8],
    entries: &[InspectedEntry],
    bytes: &mut [u8],
    fail: Option<(usize, bool)>,
) -> Result<(usize, Vec<InspectedEntry>), String> {
    let manifest = validate_entries(entries)?;
    let expected_header = header(source, &manifest)?;
    // Exact canonical envelope checks versions, geometry, source identity,
    // source manifest and reserved bytes before any littlefs calls.
    if bytes.len() != IMAGE_BYTES
        || bytes[450] != PARTITION_TYPE
        || bytes[454..458] != (PARTITION_LBA as u32).to_le_bytes()
        || bytes[458..462] != ((IMAGE_BYTES / 512 - PARTITION_LBA) as u32).to_le_bytes()
        || bytes[510..512] != [0x55, 0xaa]
        || bytes[..450].iter().any(|b| *b != 0)
        || bytes[451..454].iter().any(|b| *b != 0)
        || bytes[462..510].iter().any(|b| *b != 0)
        || bytes[512..HEADER_OFFSET].iter().any(|b| *b != 0)
        || bytes[HEADER_OFFSET..HEADER_OFFSET + expected_header.len()] != expected_header
        || bytes[HEADER_OFFSET + expected_header.len()..MANIFEST_OFFSET]
            .iter()
            .any(|b| *b != 0)
        || bytes[MANIFEST_OFFSET..MANIFEST_OFFSET + manifest.len()] != manifest
        || bytes[MANIFEST_OFFSET + manifest.len()..VOLUME_OFFSET]
            .iter()
            .any(|b| *b != 0)
    {
        return Err("migration envelope/source/manifest mismatch or unsupported version".into());
    }
    Manifest::decode(&bytes[MANIFEST_OFFSET..MANIFEST_OFFSET + manifest.len()])?;
    let mut disk = Disk {
        bytes,
        commands: 0,
        fail,
    };
    let mut adapter = BlockAdapter::new(
        &mut disk,
        (VOLUME_OFFSET / 512) as u32,
        VOLUME_SECTORS,
        true,
    )
    .ok_or("invalid migration geometry")?;
    let mut storage = std::pin::pin!(Storage::new());
    let mut provider = checked(Provider::mount(storage.as_mut(), &mut adapter))?;
    // Complete enumeration detects unexpected entries; inspecting only the
    // expected paths would miss extra files or ambiguous case aliases.
    let mut pending = vec!["/".to_string()];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        let mut ended = false;
        for cursor in 0..=1024 {
            let Some(entry) =
                checked(provider.directory_entry(provider_path(&directory)?, cursor))?
            else {
                ended = true;
                break;
            };
            let len = entry
                .name
                .iter()
                .position(|b| *b == 0)
                .ok_or("unterminated candidate name")?;
            let name = std::str::from_utf8(&entry.name[..len]).map_err(|e| e.to_string())?;
            let path = format!(
                "{}{name}",
                if directory == "/" {
                    "/".into()
                } else {
                    format!("{directory}/")
                }
            );
            provider_path(&path)?;
            if found.len() > entries.len() {
                return Err("candidate entry quota/mismatch".into());
            }
            if entry.metadata.directory {
                pending.push(path.clone());
            }
            found.push((path, entry.metadata));
        }
        if !ended {
            return Err("candidate directory enumeration exhausted".into());
        }
    }
    if found.len() != entries.len() + 1
        || !found
            .iter()
            .any(|(path, meta)| path == "/USER" && meta.directory)
    {
        return Err("candidate namespace differs".into());
    }
    let mut extracted = Vec::new();
    for entry in entries {
        let meta = found
            .iter()
            .find(|(path, _)| path == &entry.path)
            .ok_or("candidate path differs")?
            .1;
        if meta.directory != entry.directory || meta.bytes as usize != entry.data.len() {
            return Err("candidate kind/length differs".into());
        }
        let mut data = Vec::new();
        if !entry.directory {
            let id = checked(provider.open(OWNER, provider_path(&entry.path)?, OpenMode::Read))?;
            let mut buffer = [0; 4096];
            loop {
                let count = checked(provider.read_at(OWNER, id, data.len(), &mut buffer))?;
                if count == 0 {
                    break;
                }
                if data.len() + count > entry.data.len() {
                    return Err("candidate file exceeds declared length".into());
                }
                data.extend_from_slice(&buffer[..count]);
            }
            checked(provider.close(OWNER, id))?;
            if data != entry.data {
                return Err("candidate payload differs".into());
            }
        }
        extracted.push(InspectedEntry {
            path: entry.path.clone(),
            directory: meta.directory,
            data,
        });
    }
    drop(provider);
    Ok((disk.commands, extracted))
}

pub(super) fn downgrade(source: &Path, candidate: &Path, destination: &Path) -> Result<(), String> {
    let source = storage_transfer::read_image(source)?;
    let mut slot = storage_conversion::selected(&source)?;
    // Read file data from the provider. The retained image binds generation,
    // insertion order and identity, none of which littlefs can supply alone.
    let (_, entries) = verify_with(
        &source,
        &slot.entries,
        &mut read_candidate(candidate)?,
        None,
    )?;
    slot.entries = entries;
    storage_conversion::publish(&slot, destination, false, &mut |_| Ok(()))?;
    println!("Published verified littlefs contents as read-only GFS2 v3");
    Ok(())
}

fn read_candidate(path: &Path) -> Result<Vec<u8>, String> {
    if !fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("migration requires a regular non-symlink candidate".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("candidate is not regular".into());
    }
    let mut bytes = Vec::new();
    file.take(IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() != IMAGE_BYTES {
        return Err("migration candidate image size differs".into());
    }
    Ok(bytes)
}

pub(super) fn migrate(source: &Path, destination: &Path) -> Result<(), String> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err("migration destination already exists".into());
    }
    let source = storage_transfer::read_image(source)?;
    let entries = source_entries(&source)?;
    let bytes = build_candidate(&source, &entries)?;
    publish(destination, &source, &entries, &bytes, |_| Ok(()))?;
    println!("littlefs migration candidate published; source preserved; no activation");
    Ok(())
}

fn publish(
    destination: &Path,
    source: &[u8],
    entries: &[InspectedEntry],
    bytes: &[u8],
    mut checkpoint: impl FnMut(storage_transfer::Point) -> Result<(), String>,
) -> Result<(), String> {
    storage_transfer::publish_checked(
        destination,
        bytes,
        |path| {
            let mut reopened = read_candidate(path)?;
            verify_bytes(source, entries, &mut reopened)?;
            Ok(reopened)
        },
        &mut checkpoint,
    )
}

pub(super) fn verify(source: &Path, candidate: &Path) -> Result<(), String> {
    let source = storage_transfer::read_image(source)?;
    let entries = source_entries(&source)?;
    verify_bytes(&source, &entries, &mut read_candidate(candidate)?)?;
    println!("migration candidate matches retained source and complete namespace; no activation");
    Ok(())
}

#[cfg(test)]
#[path = "storage_import_tests.rs"]
mod tests;
