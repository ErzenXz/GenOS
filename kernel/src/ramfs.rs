use core::str;

const MAGIC: &[u8; 4] = b"GRD1";

#[derive(Clone, Copy)]
pub struct File<'a> {
    pub name: &'a str,
    pub data: &'a [u8],
}

pub struct RamFs<'a> {
    bytes: &'a [u8],
    count: usize,
}

impl<'a> RamFs<'a> {
    /// Borrow an already admitted image. The caller owns its storage lifetime;
    /// parsing cannot manufacture a reference from an arbitrary physical address.
    ///
    /// ```compile_fail
    /// let fs = {
    ///     let image = [0u8; 8];
    ///     kernel::ramfs::RamFs::from_initrd(&image)
    /// };
    /// let _ = fs.bytes();
    /// ```
    pub fn from_initrd(bytes: &'a [u8]) -> Self {
        Self::from_bytes(bytes)
    }

    fn empty() -> Self {
        Self {
            bytes: &[],
            count: 0,
        }
    }

    /// Admit every declared record before exposing any file. The archive is
    /// borrowed without allocation; record count and work are bounded by bytes.
    pub fn from_bytes(bytes: &'a [u8]) -> Self {
        if bytes.get(..4) != Some(MAGIC) {
            return Self::empty();
        }
        let Some(count) = read_u32(bytes, 4).map(|value| value as usize) else {
            return Self::empty();
        };
        if count > bytes.len().saturating_sub(8) / 6 {
            return Self::empty();
        }
        let archive = Self { bytes, count };
        if archive.iter().count() != count {
            return Self::empty();
        }
        archive
    }

    #[allow(dead_code)]
    // Retained for the deferred graphical file browser.
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn iter(&self) -> RamFsIter<'a> {
        RamFsIter {
            bytes: self.bytes,
            remaining: self.count,
            offset: 8,
        }
    }

    pub fn find(&self, name: &str) -> Option<File<'a>> {
        self.iter().find(|file| file.name == name)
    }
}

pub struct RamFsIter<'a> {
    bytes: &'a [u8],
    remaining: usize,
    offset: usize,
}

impl<'a> Iterator for RamFsIter<'a> {
    type Item = File<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        let result = self.next_record();
        if result.is_none() {
            self.remaining = 0;
        }
        result
    }
}

impl<'a> RamFsIter<'a> {
    fn next_record(&mut self) -> Option<File<'a>> {
        let name_len = read_u16(self.bytes, self.offset)? as usize;
        let data_len = read_u32(self.bytes, self.offset.checked_add(2)?)? as usize;
        let name_start = self.offset.checked_add(6)?;
        let name_end = name_start.checked_add(name_len)?;
        let data_start = name_end;
        let data_end = data_start.checked_add(data_len)?;
        let name = str::from_utf8(self.bytes.get(name_start..name_end)?).ok()?;
        let data = self.bytes.get(data_start..data_end)?;
        self.offset = data_end;
        self.remaining -= 1;
        Some(File { name, data })
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bytes = b"GRD1".to_vec();
        bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
        for (name, data) in files {
            bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
            bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(data);
        }
        bytes
    }

    fn rejected(bytes: &[u8]) {
        let before = bytes.to_vec();
        let fs = RamFs::from_bytes(bytes);
        assert_eq!(fs.count(), 0);
        assert!(fs.bytes().is_empty());
        assert!(fs.find("INIT.ELF").is_none());
        let mut iter = fs.iter();
        assert!(iter.next().is_none());
        assert!(iter.next().is_none());
        assert_eq!(bytes, before);
    }

    #[test]
    fn valid_archive_borrows_exact_binary_bytes_and_finds_named_records() {
        let bytes = archive(&[("INIT.ELF", &[0, 255, 1]), ("EMPTY", &[])]);
        let fs = RamFs::from_bytes(&bytes);
        assert_eq!(fs.count(), 2);
        assert_eq!(fs.bytes().as_ptr(), bytes.as_ptr());
        let file = fs.find("INIT.ELF").unwrap();
        assert_eq!(file.data, &[0, 255, 1]);
        assert_eq!(file.data.as_ptr(), bytes[22..].as_ptr());
        assert!(fs.find("init.elf").is_none());
        assert_eq!(fs.find("EMPTY").unwrap().data, &[]);
        assert_eq!(fs.iter().count(), 2);
    }

    #[test]
    fn every_truncation_and_malformed_later_record_publish_no_prefix() {
        let bytes = archive(&[("INIT.ELF", b"first"), ("SECOND", b"second")]);
        for cutoff in 0..bytes.len() {
            rejected(&bytes[..cutoff]);
        }
        let mut malformed = bytes.clone();
        malformed[0] = b'X';
        rejected(&malformed);
        malformed = bytes.clone();
        malformed[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        rejected(&malformed);
        malformed = bytes.clone();
        malformed[10..14].copy_from_slice(&u32::MAX.to_le_bytes());
        rejected(&malformed);
        malformed = bytes;
        let second_name = 8 + 6 + "INIT.ELF".len() + 5 + 6;
        malformed[second_name] = 255;
        rejected(&malformed);
    }

    #[test]
    fn count_exhaustion_is_bounded_and_rejection_allows_fresh_admission() {
        let mut bytes = archive(&[("", &[]), ("", &[])]);
        assert_eq!(RamFs::from_bytes(&bytes).iter().count(), 2);
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        rejected(&bytes);
        bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        rejected(&bytes);
        bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(RamFs::from_bytes(&bytes).count(), 2);
        let empty = archive(&[]);
        assert_eq!(RamFs::from_bytes(&empty).bytes(), empty);
    }

    #[test]
    fn dropped_partial_iteration_and_repeated_end_leave_borrowed_archive_intact() {
        let bytes = archive(&[("ONE", b"1"), ("TWO", b"2")]);
        let before = bytes.clone();
        let fs = RamFs::from_bytes(&bytes);
        {
            let mut iter = fs.iter();
            assert_eq!(iter.next().unwrap().name, "ONE");
        }
        assert_eq!(fs.iter().count(), 2);
        let mut iter = fs.iter();
        assert!(iter.next().is_some());
        assert!(iter.next().is_some());
        for _ in 0..4 {
            assert!(iter.next().is_none());
        }
        assert_eq!(bytes, before);
        assert_eq!(fs.find("TWO").unwrap().data, b"2");
    }

    #[test]
    fn declared_count_keeps_trailing_bytes_out_of_iteration() {
        let mut bytes = archive(&[("ONE", b"1")]);
        bytes.extend_from_slice(b"ignored trailing bytes");
        let fs = RamFs::from_bytes(&bytes);
        assert_eq!(fs.count(), 1);
        assert_eq!(fs.iter().count(), 1);
        assert_eq!(fs.bytes(), bytes);
    }

    #[test]
    fn failed_iterator_retires_remaining_work_even_for_wrapping_offsets() {
        let bytes = archive(&[("ONE", b"1")]);
        for offset in [bytes.len(), usize::MAX - 1, usize::MAX] {
            let mut iter = RamFsIter {
                bytes: &bytes,
                remaining: usize::MAX,
                offset,
            };
            assert!(iter.next().is_none());
            assert_eq!(iter.remaining, 0);
            assert!(iter.next().is_none());
        }
    }

    #[test]
    fn image_borrows_exact_storage_and_iterator_exhausts_without_mutation() {
        let image = b"GRD1\x01\0\0\0\x01\0\x03\0\0\0Aabc";
        {
            let fs = RamFs::from_initrd(image);
            assert_eq!(fs.bytes().as_ptr(), image.as_ptr());
            assert_eq!(fs.count(), 1);
            let mut files = fs.iter();
            let file = files.next().unwrap();
            assert_eq!(file.name, "A");
            assert_eq!(file.data, b"abc");
            assert!(files.next().is_none());
            assert!(files.next().is_none());
            assert!(fs.find("missing").is_none());
            assert_eq!(fs.find("A").unwrap().data, b"abc");
        }
        // Ending one view neither clears nor retires the caller's allocation.
        assert_eq!(RamFs::from_initrd(image).bytes(), image);
    }

    #[test]
    fn malformed_and_exhausted_images_never_yield_out_of_extent_bytes() {
        let image = b"GRD1\x01\0\0\0\x01\0\x03\0\0\0Aabc";
        for length in 0..image.len() {
            assert!(RamFs::from_initrd(&image[..length]).iter().next().is_none());
        }
        for bytes in [
            &b"BAD!\0\0\0\0"[..],
            &b"GRD1\xff\xff\xff\xff"[..],
            &b"GRD1\x01\0\0\0\xff\xff\xff\xff\xff\xff"[..],
            &b"GRD1\x01\0\0\0\x01\0\0\0\0\0\xff"[..],
        ] {
            let fs = RamFs::from_initrd(bytes);
            let mut files = fs.iter();
            for _ in 0..4 {
                assert!(files.next().is_none());
            }
        }
    }
}
