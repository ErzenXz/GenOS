//! GenOS x86-64 update payload. All offsets are implicit, all lengths bounded.
use crate::kernel_elf::Image;
use alloc::vec::Vec;
pub use genos_abi::USER_ABI_VERSION as ABI;
use sha2::{Digest, Sha256};

pub const LIMIT: usize = 16 * 1024 * 1024;
pub const BLOCK: usize = 512;
const MAGIC: &[u8; 8] = b"GENOSAB1";

pub fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn word(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize
}

fn archive(mut bytes: &[u8]) -> Option<()> {
    if bytes.get(..4)? != b"GRD1" || bytes.len() < 8 {
        return None;
    }
    let count = word(&bytes[4..]);
    if !(2..=1024).contains(&count) {
        return None;
    }
    bytes = &bytes[8..];
    let mut required = [false; 2];
    for _ in 0..count {
        let header = bytes.get(..6)?;
        let name_len = u16::from_le_bytes([header[0], header[1]]) as usize;
        let size = word(&header[2..]);
        let name = core::str::from_utf8(bytes.get(6..6 + name_len)?).ok()?;
        if name.is_empty() || name.contains('\0') {
            return None;
        }
        bytes = bytes.get(6 + name_len..)?;
        let data = bytes.get(..size)?;
        if let Some(index) = ["INIT.ELF", "SHELL.ELF"].iter().position(|&n| n == name) {
            if required[index] || !data.starts_with(b"\x7fELF") {
                return None;
            }
            required[index] = true;
        }
        bytes = &bytes[size..];
    }
    (bytes.is_empty() && required == [true; 2]).then_some(())
}

pub fn admit(bytes: &[u8], release: u64) -> Option<(&[u8], &[u8])> {
    if !(BLOCK..=LIMIT).contains(&bytes.len())
        || !bytes.len().is_multiple_of(BLOCK)
        || &bytes[..8] != MAGIC
        || bytes[8..16] != ABI.to_le_bytes()
        || release == 0
        || bytes[16..24] != release.to_le_bytes()
        || bytes[32..BLOCK].iter().any(|&b| b != 0)
    {
        return None;
    }
    let middle = BLOCK.checked_add(word(&bytes[24..]))?;
    let end = middle.checked_add(word(&bytes[28..]))?;
    let padding = bytes.get(end..)?;
    if padding.len() >= BLOCK || padding.iter().any(|&b| b != 0) {
        return None;
    }
    let kernel = bytes.get(BLOCK..middle)?;
    let initrd = bytes.get(middle..end)?;
    Image::parse(kernel).ok()?;
    archive(initrd)?;
    Some((kernel, initrd))
}

pub fn pack(kernel: &[u8], initrd: &[u8], release: u64) -> Option<Vec<u8>> {
    let len = BLOCK.checked_add(kernel.len())?.checked_add(initrd.len())?;
    if len > LIMIT {
        return None;
    }
    let mut bytes = alloc::vec![0; len.next_multiple_of(BLOCK)];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..16].copy_from_slice(&ABI.to_le_bytes());
    bytes[16..24].copy_from_slice(&release.to_le_bytes());
    bytes[24..28].copy_from_slice(&(kernel.len() as u32).to_le_bytes());
    bytes[28..32].copy_from_slice(&(initrd.len() as u32).to_le_bytes());
    bytes[BLOCK..BLOCK + kernel.len()].copy_from_slice(kernel);
    bytes[BLOCK + kernel.len()..len].copy_from_slice(initrd);
    admit(&bytes, release)?;
    Some(bytes)
}
