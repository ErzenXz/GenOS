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
        if bytes.len() < 8 || bytes.get(0..4) != Some(MAGIC) {
            return Self {
                bytes: &[],
                count: 0,
            };
        }
        let count = read_u32(bytes, 4).unwrap_or(0) as usize;
        Self { bytes, count }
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
        let name_len = read_u16(self.bytes, self.offset)? as usize;
        let data_len = read_u32(self.bytes, self.offset + 2)? as usize;
        let name_start = self.offset + 6;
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
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
