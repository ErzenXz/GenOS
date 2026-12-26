//! Bounded immutable storage lookup and process-owned executable authority.
use core::sync::atomic::{AtomicU64, Ordering};

use crate::capability::{HandleKind, HandleTable};

const CAPACITY: usize = 4;
const TAG: u64 = 0xd2 << 56;
const GENERATION_MAX: u64 = (1u64 << 48) - 1;
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn allocate_generation(sequence: &AtomicU64) -> Result<u64, Error> {
    sequence
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |next| {
            (next > 0 && next < GENERATION_MAX).then(|| next + 1)
        })
        .map_err(|_| Error::Unavailable)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Unsupported,
    Unavailable,
}

/// Inspect the complete container, including entries after a matching name.
/// A malformed tail or ambiguous duplicate must never select an executable.
pub fn find<'a>(storage: &'a [u8], name: &str) -> Result<&'a [u8], Error> {
    if name.is_empty()
        || name.len() > 16
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        || storage.get(..4) != Some(b"GRD1")
    {
        return Err(Error::Invalid);
    }
    let count = u32::from_le_bytes(take(storage, 4, 4)?.try_into().unwrap());
    if count > 64 {
        return Err(Error::Invalid);
    }
    let mut offset = 8usize;
    let mut found = None;
    for _ in 0..count {
        let header = take(storage, offset, 6)?;
        let name_len = u16::from_le_bytes(header[..2].try_into().unwrap()) as usize;
        let data_len = u32::from_le_bytes(header[2..].try_into().unwrap()) as usize;
        offset = offset.checked_add(6).ok_or(Error::Invalid)?;
        let file_name = take(storage, offset, name_len)?;
        if file_name.is_empty() || core::str::from_utf8(file_name).is_err() {
            return Err(Error::Invalid);
        }
        offset = offset.checked_add(name_len).ok_or(Error::Invalid)?;
        let data = take(storage, offset, data_len)?;
        offset = offset.checked_add(data_len).ok_or(Error::Invalid)?;
        if file_name.len() == name.len() + 4
            && file_name[..name.len()].eq_ignore_ascii_case(name.as_bytes())
            && file_name[name.len()..].eq_ignore_ascii_case(b".APP")
        {
            if found.is_some() {
                return Err(Error::Invalid);
            }
            found = Some(data);
        }
    }
    if offset != storage.len() {
        return Err(Error::Invalid);
    }
    found.ok_or(Error::Unavailable)
}

fn take(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], Error> {
    bytes
        .get(offset..offset.checked_add(len).ok_or(Error::Invalid)?)
        .ok_or(Error::Invalid)
}

/// Versions are required storage declarations, not authentication of the image.
pub fn admit(bytes: &[u8]) -> Result<&[u8], Error> {
    let header = take(bytes, 0, 32)?;
    if &header[..8] != b"GAPP0001" {
        return Err(Error::Invalid);
    }
    let abi = u64::from_le_bytes(header[8..16].try_into().unwrap());
    let layout = u64::from_le_bytes(header[16..24].try_into().unwrap());
    let features = u64::from_le_bytes(header[24..32].try_into().unwrap());
    if abi != genos_abi::USER_ABI_VERSION
        || layout != genos_abi::USER_IMAGE_LAYOUT_VERSION
        || features & !genos_abi::USER_FEATURES != 0
    {
        return Err(Error::Unsupported);
    }
    let elf = &bytes[32..];
    crate::native_image::Plan::parse(elf).map_err(|_| Error::Invalid)?;
    Ok(elf)
}

pub struct Handles {
    entries: [Option<(u64, &'static [u8])>; CAPACITY],
}

impl Handles {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
        }
    }

    pub fn open<const N: usize>(
        &mut self,
        storage: &'static [u8],
        name: &str,
        registry: &mut HandleTable<N>,
    ) -> Result<u64, Error> {
        let bytes = find(storage, name)?;
        admit(bytes)?;
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Unavailable)?;
        let generation = allocate_generation(&NEXT_GENERATION)?;
        let handle = TAG | (generation << 8) | (slot as u64 + 1);
        if !registry.register(handle, HandleKind::Executable, 1) {
            return Err(Error::Unavailable);
        }
        self.entries[slot] = Some((handle, bytes));
        Ok(handle)
    }

    pub fn get<const N: usize>(
        &self,
        handle: u64,
        registry: &HandleTable<N>,
    ) -> Result<&'static [u8], Error> {
        if !registry.allows(handle, HandleKind::Executable, 1) {
            return Err(Error::Invalid);
        }
        let (_, bytes) = self
            .entries
            .iter()
            .flatten()
            .find(|entry| entry.0 == handle)
            .ok_or(Error::Invalid)?;
        admit(bytes)
    }

    /// Declared envelope features of a live, admitted executable. The boot
    /// container is immutable, so this is the build's request, not user input.
    pub fn features<const N: usize>(
        &self,
        handle: u64,
        registry: &HandleTable<N>,
    ) -> Result<u64, Error> {
        self.get(handle, registry)?;
        let (_, bytes) = self
            .entries
            .iter()
            .flatten()
            .find(|entry| entry.0 == handle)
            .ok_or(Error::Invalid)?;
        Ok(u64::from_le_bytes(take(bytes, 24, 8)?.try_into().unwrap()))
    }

    pub fn close<const N: usize>(&mut self, handle: u64, registry: &mut HandleTable<N>) -> bool {
        let Some(slot) = self
            .entries
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.0 == handle))
        else {
            return false;
        };
        if !registry.unregister(handle, HandleKind::Executable) {
            return false;
        }
        self.entries[slot] = None;
        true
    }

    /// The owner must revoke the shared registry at the same cleanup boundary.
    pub fn clear(&mut self) {
        self.entries = [None; CAPACITY];
    }

    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_consistent<const N: usize>(&self, registry: &HandleTable<N>) -> bool {
        self.entries
            .iter()
            .flatten()
            .all(|(handle, _)| self.get(*handle, registry).is_ok())
    }
}

impl Default for Handles {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{boxed::Box, vec::Vec};

    fn application() -> Vec<u8> {
        let mut elf = std::vec![0; 8208];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (offset, value) in [(16, 2u16), (18, 62), (52, 64), (54, 56), (56, 2)] {
            elf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        elf[20..24].copy_from_slice(&1u32.to_le_bytes());
        for (offset, value) in [(24, crate::native_image::USER_CODE), (32, 64)] {
            elf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        for (header, file, address, flags) in [
            (64, 4096, crate::native_image::USER_CODE, 5u32),
            (120, 8192, crate::native_image::USER_DATA, 6),
        ] {
            elf[header..header + 4].copy_from_slice(&1u32.to_le_bytes());
            elf[header + 4..header + 8].copy_from_slice(&flags.to_le_bytes());
            for (offset, value) in [(8, file), (16, address), (32, 16), (40, 4096), (48, 4096)] {
                elf[header + offset..header + offset + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        let mut bytes = b"GAPP0001".to_vec();
        bytes.extend_from_slice(&genos_abi::USER_ABI_VERSION.to_le_bytes());
        bytes.extend_from_slice(&genos_abi::USER_IMAGE_LAYOUT_VERSION.to_le_bytes());
        bytes.extend_from_slice(&genos_abi::USER_FEATURES.to_le_bytes());
        bytes.extend_from_slice(&elf);
        bytes
    }

    fn container(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bytes = b"GRD1".to_vec();
        bytes.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (name, data) in entries {
            bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
            bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(data);
        }
        bytes
    }

    fn storage() -> &'static [u8] {
        Box::leak(container(&[("COUNT.APP", &application())]).into_boxed_slice())
    }

    #[test]
    fn complete_container_validation_and_name_bounds() {
        let bytes = container(&[("other", b"x"), ("CoUnT.aPp", b"payload")]);
        assert_eq!(find(&bytes, "count"), Ok(b"payload".as_slice()));
        assert_eq!(find(&bytes, "missing"), Err(Error::Unavailable));
        for name in ["", "../count", "count.app", "a b", "é", "abcdefghijklmnopq"] {
            assert_eq!(find(&bytes, name), Err(Error::Invalid));
        }
        for len in 0..bytes.len() {
            assert_eq!(find(&bytes[..len], "count"), Err(Error::Invalid));
        }
        let duplicate = container(&[("COUNT.APP", b"one"), ("count.app", b"two")]);
        assert_eq!(find(&duplicate, "count"), Err(Error::Invalid));
        let mut trailing = container(&[("COUNT.APP", b"one")]);
        trailing.push(0);
        assert_eq!(find(&trailing, "count"), Err(Error::Invalid));
        let mut excessive = b"GRD1".to_vec();
        excessive.extend_from_slice(&65u32.to_le_bytes());
        assert_eq!(find(&excessive, "count"), Err(Error::Invalid));
        let mut invalid_name = container(&[("COUNT.APP", b"one"), ("x", b"")]);
        let index = invalid_name.len() - 1;
        invalid_name[index] = 255;
        assert_eq!(find(&invalid_name, "count"), Err(Error::Invalid));
        let bounds = container(&[("0123456789_-abcd.APP", b"ok")]);
        assert_eq!(find(&bounds, "0123456789_-abcd"), Ok(b"ok".as_slice()));
        let maximal = container(&[("other", b"".as_slice()); 64]);
        assert_eq!(find(&maximal, "count"), Err(Error::Unavailable));
        let mut impossible = container(&[("COUNT.APP", b"")]);
        impossible[10..14].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(find(&impossible, "count"), Err(Error::Invalid));
    }

    #[test]
    fn envelope_and_whole_elf_admission() {
        let bytes = application();
        assert_eq!(admit(&bytes), Ok(&bytes[32..]));
        for len in 0..32 {
            assert_eq!(admit(&bytes[..len]), Err(Error::Invalid));
        }
        for offset in [8, 16, 24] {
            let mut bad = bytes.clone();
            bad[offset..offset + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert_eq!(admit(&bad), Err(Error::Unsupported));
        }
        for offset in [0, 32] {
            let mut bad = bytes.clone();
            bad[offset] ^= 255;
            assert_eq!(admit(&bad), Err(Error::Invalid));
        }
        let mut late_wx = bytes.clone();
        late_wx[32 + 124..32 + 128].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(admit(&late_wx), Err(Error::Invalid));
        let mut optional = bytes;
        optional[24..32].fill(0);
        assert!(admit(&optional).is_ok());
    }

    #[test]
    fn table_exhaustion_preserves_every_entry_and_reuse_denies_stale() {
        let storage = storage();
        let mut handles = Handles::new();
        let mut registry = HandleTable::<8>::new();
        let mut opened = [0; CAPACITY];
        for handle in &mut opened {
            *handle = handles.open(storage, "count", &mut registry).unwrap();
        }
        assert_eq!(handles.len(), CAPACITY);
        assert_eq!(
            handles.open(storage, "count", &mut registry),
            Err(Error::Unavailable)
        );
        for handle in opened {
            assert!(handles.get(handle, &registry).is_ok());
        }
        assert!(handles.close(opened[0], &mut registry));
        assert!(!handles.close(opened[0], &mut registry));
        let replacement = handles.open(storage, "count", &mut registry).unwrap();
        assert_ne!(replacement, opened[0]);
        assert_eq!(handles.get(opened[0], &registry), Err(Error::Invalid));
        assert!(handles.is_consistent(&registry));
        for handle in opened.into_iter().skip(1).chain([replacement]) {
            assert!(handles.close(handle, &mut registry));
        }
        assert!(handles.is_empty());
        assert!(registry.is_empty());
    }

    #[test]
    fn registry_exhaustion_and_bad_image_publish_nothing() {
        let mut handles = Handles::new();
        let mut registry = HandleTable::<1>::new();
        assert!(registry.register(7, HandleKind::File, 1));
        assert_eq!(
            handles.open(storage(), "count", &mut registry),
            Err(Error::Unavailable)
        );
        assert!(handles.is_empty());
        assert_eq!(registry.len(), 1);
        assert!(registry.allows(7, HandleKind::File, 1));
        let bad = Box::leak(container(&[("BAD.APP", b"not an envelope")]).into_boxed_slice());
        assert_eq!(handles.open(bad, "bad", &mut registry), Err(Error::Invalid));
        assert!(handles.is_empty());
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn metadata_and_exact_registry_are_both_required() {
        let mut handles = Handles::new();
        let mut registry = HandleTable::<4>::new();
        let handle = handles.open(storage(), "count", &mut registry).unwrap();
        let foreign = Handles::new();
        assert_eq!(foreign.get(handle, &registry), Err(Error::Invalid));
        assert_eq!(
            handles.features(handle, &registry),
            Ok(genos_abi::USER_FEATURES)
        );
        for (owner, table, id) in [
            (&foreign, &registry, handle),
            (&handles, &HandleTable::<4>::new(), handle),
            (&handles, &registry, handle ^ 256),
        ] {
            assert_eq!(owner.features(id, table), Err(Error::Invalid));
        }
        assert_eq!(
            handles.get(handle, &HandleTable::<4>::new()),
            Err(Error::Invalid)
        );
        assert_eq!(handles.get(handle ^ 256, &registry), Err(Error::Invalid));
        assert!(registry.unregister(handle, HandleKind::Executable));
        assert!(!handles.close(handle, &mut registry));
        assert_eq!(handles.len(), 1);
        for (kind, rights) in [(HandleKind::File, 1), (HandleKind::Executable, 0)] {
            assert!(registry.register(handle, kind, rights));
            assert_eq!(handles.get(handle, &registry), Err(Error::Invalid));
            assert!(!handles.is_consistent(&registry));
            assert!(registry.unregister(handle, kind));
        }
        assert!(registry.register(handle, HandleKind::Executable, 1));
        assert!(handles.is_consistent(&registry));
        handles.clear();
        registry.clear();
        assert_eq!(handles.get(handle, &registry), Err(Error::Invalid));
        assert!(handles.is_empty());
        assert!(handles.is_consistent(&registry));
    }

    #[test]
    fn generation_exhaustion_never_wraps_or_reissues() {
        let sequence = AtomicU64::new(GENERATION_MAX - 1);
        assert_eq!(allocate_generation(&sequence), Ok(GENERATION_MAX - 1));
        for _ in 0..3 {
            assert_eq!(allocate_generation(&sequence), Err(Error::Unavailable));
            assert_eq!(sequence.load(Ordering::Acquire), GENERATION_MAX);
        }
        for invalid in [0, u64::MAX] {
            let sequence = AtomicU64::new(invalid);
            assert_eq!(allocate_generation(&sequence), Err(Error::Unavailable));
            assert_eq!(sequence.load(Ordering::Acquire), invalid);
        }
    }
}
