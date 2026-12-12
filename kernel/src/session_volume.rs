//! Boot-local files in /TMP. The persistent snapshot never owns these blocks.
//! The runtime serializes access and checks process rights before dispatch.
use crate::{
    console_text::FixedText,
    path_policy::{paths_equal, valid_absolute_path},
    vfs::{NodeKind, VfsError},
};

pub const ROOT: &str = "/TMP";
pub const SEED: &str = "/TMP/SESSION.TXT";
pub const FILE_BYTES: usize = 1 << 20;
pub const ENTRIES: usize = 1024;
const BLOCK: usize = 4096;
const FILE_BLOCKS: usize = FILE_BYTES / BLOCK;
const BLOCKS: usize = 512;

pub fn owns(path: &str) -> bool {
    path.get(..5)
        .is_some_and(|prefix| paths_equal(prefix, "/TMP/"))
        && !paths_equal(path, SEED)
        && valid_absolute_path(path)
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub path: FixedText,
    pub kind: NodeKind,
    pub size: usize,
}

impl Entry {
    const EMPTY: Self = Self {
        path: FixedText::empty(),
        kind: NodeKind::File,
        size: 0,
    };

    fn child_of(&self, parent: &str) -> bool {
        self.path
            .as_str()
            .rsplit_once('/')
            .is_some_and(|(dir, _)| paths_equal(parent, dir))
    }
}

/// A zero block number means unallocated. Only bytes below the current
/// file length are readable. Growth fills every intervening byte before
/// publishing a longer length, including after truncate and block reuse.
pub struct SessionVolume {
    entries: [Entry; ENTRIES],
    pages: [[u16; FILE_BLOCKS]; ENTRIES],
    used: [bool; BLOCKS],
    data: [[u8; BLOCK]; BLOCKS],
}

impl SessionVolume {
    pub const fn new() -> Self {
        Self {
            entries: [Entry::EMPTY; ENTRIES],
            pages: [[0; FILE_BLOCKS]; ENTRIES],
            used: [false; BLOCKS],
            data: [[0; BLOCK]; BLOCKS],
        }
    }

    fn index(&self, path: &str) -> Option<usize> {
        if !owns(path) {
            return None;
        }
        self.entries
            .iter()
            .position(|entry| paths_equal(entry.path.as_str(), path))
    }

    pub fn is_directory(&self, path: &str) -> bool {
        paths_equal(path, ROOT)
            || self
                .index(path)
                .is_some_and(|i| self.entries[i].kind == NodeKind::Directory)
    }

    pub fn entry(&self, directory: &str, cursor: usize) -> Result<Option<Entry>, VfsError> {
        if !self.is_directory(directory) {
            return Err(VfsError::NotDirectory);
        }
        Ok(self
            .entries
            .iter()
            .filter(|entry| entry.child_of(directory))
            .nth(cursor)
            .copied())
    }

    fn insert(&mut self, path: &str, kind: NodeKind) -> Result<Entry, VfsError> {
        if !owns(path) {
            return Err(VfsError::InvalidPath);
        }
        if self.index(path).is_some() {
            return Err(VfsError::Exists);
        }
        let (parent, _) = path.rsplit_once('/').ok_or(VfsError::InvalidPath)?;
        if !self.is_directory(parent) {
            return Err(VfsError::NotDirectory);
        }
        let slot = self
            .entries
            .iter_mut()
            .find(|entry| entry.path.is_empty())
            .ok_or(VfsError::NoSpace)?;
        *slot = Entry {
            path: FixedText::from_str(path),
            kind,
            size: 0,
        };
        Ok(*slot)
    }

    pub fn mkdir(&mut self, path: &str) -> Result<(), VfsError> {
        self.insert(path, NodeKind::Directory).map(|_| ())
    }

    pub fn open(&mut self, path: &str, writable: bool) -> Result<Entry, VfsError> {
        match self.index(path) {
            Some(i) if writable && self.entries[i].kind == NodeKind::Directory => {
                Err(VfsError::IsDirectory)
            }
            Some(i) => Ok(self.entries[i]),
            None if writable => self.insert(path, NodeKind::File),
            None => Err(VfsError::NotFound),
        }
    }

    fn file(&self, path: &str) -> Result<usize, VfsError> {
        let i = self.index(path).ok_or(VfsError::NotFound)?;
        if self.entries[i].kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        Ok(i)
    }

    pub fn read(&self, path: &str, offset: usize, bytes: &mut [u8]) -> Result<usize, VfsError> {
        let i = self.file(path)?;
        let count = bytes.len().min(self.entries[i].size.saturating_sub(offset));
        let mut copied = 0;
        while copied < count {
            let position = offset + copied;
            let block = self.pages[i][position / BLOCK] as usize - 1;
            let start = position % BLOCK;
            let n = (count - copied).min(BLOCK - start);
            bytes[copied..copied + n].copy_from_slice(&self.data[block][start..start + n]);
            copied += n;
        }
        Ok(count)
    }

    fn ensure_block(&mut self, index: usize, page: usize) -> Option<usize> {
        let slot = &mut self.pages[index][page];
        if *slot == 0 {
            let free = self.used.iter().position(|used| !used)?;
            self.used[free] = true;
            *slot = (free + 1) as u16;
        }
        Some(*slot as usize - 1)
    }

    /// Replace a session file under the coordinator's exclusive borrow.
    /// Preflight both quotas before releasing an existing destination.
    pub fn transfer(
        &mut self,
        legacy: &crate::vfs::RamVfs,
        effect: crate::file_tool_command::Effect,
    ) -> Result<(), VfsError> {
        let source = effect.source.as_str();
        let target = effect.target.as_str();
        if !owns(target)
            || !self.is_directory(target.rsplit_once('/').ok_or(VfsError::InvalidPath)?.0)
        {
            return Err(VfsError::InvalidPath);
        }
        let existing = self.index(target);
        if existing.is_some_and(|i| self.entries[i].kind == NodeKind::Directory) {
            return Err(VfsError::IsDirectory);
        }
        if effect.moved {
            let i = self.file(source)?;
            if existing.is_some() && existing != Some(i) {
                self.remove(target)?;
            }
            self.entries[i].path = effect.target;
            return Ok(());
        }
        let (from, bytes, length) = if owns(source) {
            let i = self.file(source)?;
            if existing == Some(i) {
                return Ok(());
            }
            (Some(i), &[][..], self.entries[i].size)
        } else {
            let bytes = legacy.read(source)?;
            (None, bytes, bytes.len())
        };
        let needed = length.div_ceil(BLOCK);
        let reusable = existing.map_or(0, |i| self.entries[i].size.div_ceil(BLOCK));
        if needed > reusable + self.used.iter().filter(|used| !**used).count() {
            return Err(VfsError::NoSpace);
        }
        let destination = if let Some(i) = existing {
            self.truncate(target)?;
            i
        } else {
            self.insert(target, NodeKind::File)?;
            self.index(target).expect("new session entry")
        };
        for page in 0..needed {
            let block = self
                .ensure_block(destination, page)
                .expect("preflighted copy capacity");
            if let Some(i) = from {
                let src = self.pages[i][page] as usize - 1;
                self.data.copy_within(src..src + 1, block);
            } else {
                let start = page * BLOCK;
                let part = &bytes[start..(start + BLOCK).min(length)];
                self.data[block][..part.len()].copy_from_slice(part);
            }
        }
        self.entries[destination].size = length;
        Ok(())
    }

    /// Caller holds the persistent rollback view for the whole transfer.
    pub fn copy_to_persistent(
        &self,
        path: &str,
        vfs: &mut crate::vfs::RamVfs,
        target: &str,
    ) -> Result<(), VfsError> {
        let index = self.file(path)?;
        let size = self.entries[index].size;
        if size > vfs.file_limit() {
            return Err(VfsError::NoSpace);
        }
        vfs.write(target, &[])?;
        for start in (0..size).step_by(BLOCK) {
            let block = self.pages[index][start / BLOCK] as usize - 1;
            vfs.append(target, &self.data[block][..(size - start).min(BLOCK)])?;
        }
        Ok(())
    }

    /// Export only a complete file. A short persistent destination must
    /// reject the copy before starting a disk transaction.
    pub fn export(&self, path: &str, output: &mut [u8]) -> Result<usize, VfsError> {
        if self.entries[self.file(path)?].size > output.len() {
            return Err(VfsError::NoSpace);
        }
        self.read(path, 0, output)
    }

    pub fn write(&mut self, path: &str, offset: usize, bytes: &[u8]) -> Result<usize, VfsError> {
        let i = self.file(path)?;
        if offset > self.entries[i].size {
            return Err(VfsError::InvalidOffset);
        }
        let limit = bytes.len().min(FILE_BYTES - offset);
        let mut copied = 0;
        while copied < limit {
            let position = offset + copied;
            let Some(block) = self.ensure_block(i, position / BLOCK) else {
                break;
            };
            let start = position % BLOCK;
            let n = (limit - copied).min(BLOCK - start);
            self.data[block][start..start + n].copy_from_slice(&bytes[copied..copied + n]);
            copied += n;
        }
        if copied == 0 && !bytes.is_empty() {
            return Err(VfsError::NoSpace);
        }
        self.entries[i].size = self.entries[i].size.max(offset + copied);
        Ok(copied)
    }

    pub fn truncate(&mut self, path: &str) -> Result<(), VfsError> {
        let i = self.file(path)?;
        for page in &mut self.pages[i] {
            if *page == 0 {
                break;
            }
            self.used[*page as usize - 1] = false;
            *page = 0;
        }
        self.entries[i].size = 0;
        Ok(())
    }

    pub fn remove(&mut self, path: &str) -> Result<(), VfsError> {
        let i = self.index(path).ok_or(VfsError::NotFound)?;
        if self.entries[i].kind == NodeKind::Directory {
            if self.entries.iter().any(|entry| entry.child_of(path)) {
                return Err(VfsError::NotEmpty);
            }
        } else {
            self.truncate(path)?;
        }
        self.entries[i] = Entry::EMPTY;
        Ok(())
    }
}

impl Default for SessionVolume {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scoped_cell::ScopedCell;

    #[test]
    fn capacity_short_io_and_reused_blocks_preserve_exact_file_lengths() {
        static VOLUME: ScopedCell<SessionVolume> = ScopedCell::new(SessionVolume::new());
        VOLUME
            .try_with(|v| {
                for path in ["/TMP/A", "/TMP/B", "/TMP/C"] {
                    v.open(path, true).unwrap();
                }
                for path in ["/TMP/A", "/TMP/B"] {
                    for page in 0..FILE_BLOCKS {
                        assert_eq!(v.write(path, page * BLOCK, &[page as u8; BLOCK]), Ok(BLOCK));
                    }
                    assert_eq!(v.write(path, FILE_BYTES - 1, b"ab"), Ok(1));
                    assert_eq!(v.write(path, FILE_BYTES, b"abc"), Err(VfsError::NoSpace));
                    assert_eq!(v.write(path, FILE_BYTES, b""), Ok(0));
                }
                assert_eq!(v.write("/TMP/C", 0, b"z"), Err(VfsError::NoSpace));
                let mut data = [0; 4];
                assert_eq!(v.read("/tmp/a", BLOCK - 2, &mut data), Ok(4));
                assert_eq!(data, [0, 0, 1, 1]);
                v.truncate("/TMP/A").unwrap();
                assert_eq!(v.write("/TMP/C", 1, b"z"), Err(VfsError::InvalidOffset));
                assert_eq!(v.write("/TMP/C", 0, b"x"), Ok(1));
                assert_eq!(v.read("/TMP/C", 0, &mut data), Ok(1));
                assert_eq!(data[0], b'x');
                assert_eq!(v.read("/TMP/C", 1, &mut data), Ok(0));
                assert_eq!(v.read("/TMP/B", FILE_BYTES - 1, &mut data), Ok(1));
                assert_eq!(data[0], b'a');
                for path in ["/TMP/A", "/TMP/B", "/TMP/C"] {
                    v.remove(path).unwrap();
                }
                assert!(!v.used.iter().any(|used| *used));
            })
            .unwrap();
    }

    #[test]
    fn copy_preflights_space_and_export_refuses_partial_persistence() {
        use crate::file_tool_command::Effect;
        static VOLUME: ScopedCell<SessionVolume> = ScopedCell::new(SessionVolume::new());
        let mut legacy = crate::vfs::RamVfs::new();
        legacy.init_root();
        legacy.write("/A", b"keep").unwrap();
        let transfer = |source, target, moved| Effect {
            source: FixedText::from_str(source),
            target: FixedText::from_str(target),
            moved,
        };
        VOLUME
            .try_with(|v| {
                v.transfer(&legacy, transfer("/A", "/TMP/D", false))
                    .unwrap();
                v.open("/TMP/L", true).unwrap();
                for page in 0..FILE_BLOCKS {
                    v.write("/TMP/L", page * BLOCK, &[page as u8; BLOCK])
                        .unwrap();
                }
                v.open("/TMP/FILL", true).unwrap();
                v.write("/TMP/FILL", 0, b"x").unwrap();
                let mut output = [0; 512];
                assert_eq!(v.export("/TMP/L", &mut output), Err(VfsError::NoSpace));
                assert_eq!(output, [0; 512]);
                let copy = transfer("/TMP/L", "/TMP/D", false);
                assert_eq!(v.transfer(&legacy, copy), Err(VfsError::NoSpace));
                assert_eq!(v.export("/TMP/D", &mut output), Ok(4));
                assert_eq!(&output[..4], b"keep");
                v.remove("/TMP/FILL").unwrap();
                v.transfer(&legacy, copy).unwrap();
                v.transfer(&legacy, transfer("/TMP/D", "/TMP/L", true))
                    .unwrap();
                assert_eq!(v.read("/tmp/l", FILE_BYTES - 1, &mut output), Ok(1));
                assert_eq!(output[0], 255);
                assert_eq!(v.read("/tmp/d", 0, &mut output), Err(VfsError::NotFound));
                assert_eq!(v.used.iter().filter(|used| **used).count(), FILE_BLOCKS);
                assert!(v.transfer(&legacy, transfer("/A", "/TMP/L", true)).is_err());
                assert!(v.transfer(&legacy, transfer("/TMP/L", SEED, true)).is_err());
            })
            .unwrap();
    }

    #[test]
    fn namespace_quota_parent_checks_and_seed_protection() {
        static VOLUME: ScopedCell<SessionVolume> = ScopedCell::new(SessionVolume::new());
        VOLUME
            .try_with(|v| {
                for path in [
                    "/TMP",
                    "/TMP/../USER/X",
                    "/TMPX/F",
                    "/USER/A",
                    "/tmp/Session.txt",
                    "/TMP/F/X",
                ] {
                    assert!(v.open(path, true).is_err());
                }
                v.mkdir("/TMP/Work").unwrap();
                for i in 1..ENTRIES {
                    v.open(&std::format!("/tmp/work/F{i}"), true).unwrap();
                }
                assert_eq!(v.entry("/TMP", 1).unwrap().map(|e| e.size), None);
                assert_eq!(
                    v.entry("/tmp/WORK", 1022).unwrap().unwrap().path.as_str(),
                    "/tmp/work/F1023"
                );
                assert_eq!(v.mkdir("/TMP/Other"), Err(VfsError::NoSpace));
                assert_eq!(v.remove("/tmp/work"), Err(VfsError::NotEmpty));
                v.remove("/TMP/Work/F1").unwrap();
                v.mkdir("/TMP/Other").unwrap();
                assert_eq!(v.mkdir("/tmp/other"), Err(VfsError::Exists));
            })
            .unwrap();
    }
}
