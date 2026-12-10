use crate::console_text::FixedText;

pub const MAX_NODES: usize = 32;
pub const MAX_FILE_BYTES: usize = 512;
pub const MAX_PATH_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeKind {
    File,
    Directory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VfsError {
    Exists,
    NotFound,
    NoSpace,
    IsDirectory,
    NotDirectory,
    NotEmpty,
    InvalidPath,
    InvalidOffset,
}

#[derive(Clone, Copy)]
pub struct VfsNode {
    path: FixedText,
    kind: NodeKind,
    data: [u8; MAX_FILE_BYTES],
    len: usize,
}

impl VfsNode {
    pub const fn empty() -> Self {
        Self {
            path: FixedText::empty(),
            kind: NodeKind::File,
            data: [0; MAX_FILE_BYTES],
            len: 0,
        }
    }

    pub fn path(&self) -> &str {
        self.path.as_str()
    }

    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn data(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

pub struct RamVfs {
    nodes: [VfsNode; MAX_NODES],
    len: usize,
}

impl RamVfs {
    pub const fn new() -> Self {
        Self {
            nodes: [VfsNode::empty(); MAX_NODES],
            len: 0,
        }
    }

    /// Replace all owned nodes and metadata without a raw copy or heap allocation.
    pub fn copy_from(&mut self, source: &Self) {
        self.nodes.copy_from_slice(&source.nodes);
        self.len = source.len;
    }

    pub fn init_root(&mut self) {
        self.mkdir("/").expect("RAM VFS root construction failed");
    }

    pub fn seed_file(&mut self, name: &str, data: &[u8]) {
        let mut path = FixedText::from_str("/");
        path.push_str(name);
        self.write(path.as_str(), data)
            .expect("initrd file construction failed");
    }

    pub fn mkdir(&mut self, path: &str) -> Result<(), VfsError> {
        self.insert(path, NodeKind::Directory, &[])
    }

    pub fn touch(&mut self, path: &str) -> Result<(), VfsError> {
        if self.find(path).is_some() {
            return Ok(());
        }
        self.insert(path, NodeKind::File, &[])
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<(), VfsError> {
        if data.len() > MAX_FILE_BYTES {
            return Err(VfsError::NoSpace);
        }
        if let Some(index) = self.find_index(path) {
            if self.nodes[index].kind == NodeKind::Directory {
                return Err(VfsError::IsDirectory);
            }
            self.nodes[index].len = 0;
            self.write_data(index, data)
        } else {
            self.insert(path, NodeKind::File, data)
        }
    }

    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<(), VfsError> {
        if data.len() > MAX_FILE_BYTES {
            return Err(VfsError::NoSpace);
        }
        let index = if let Some(index) = self.find_index(path) {
            index
        } else {
            self.insert(path, NodeKind::File, &[])?;
            self.find_index(path).ok_or(VfsError::NotFound)?
        };
        if self.nodes[index].kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        let start = self.nodes[index].len;
        if start
            .checked_add(data.len())
            .is_none_or(|end| end > MAX_FILE_BYTES)
        {
            return Err(VfsError::NoSpace);
        }
        for (offset, byte) in data.iter().enumerate() {
            self.nodes[index].data[start + offset] = *byte;
        }
        self.nodes[index].len += data.len();
        Ok(())
    }

    /// Write the largest prefix that fits the per-file quota. A nonempty write
    /// with no capacity returns NoSpace; an empty write returns zero. Holes are
    /// rejected. The caller must commit before acknowledging this byte count.
    pub fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Result<usize, VfsError> {
        let index = self.find_index(path).ok_or(VfsError::NotFound)?;
        if self.nodes[index].kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        if offset > self.nodes[index].len {
            return Err(VfsError::InvalidOffset);
        }
        let count = data.len().min(MAX_FILE_BYTES - offset);
        if count == 0 && !data.is_empty() {
            return Err(VfsError::NoSpace);
        }
        let end = offset + count;
        self.nodes[index].data[offset..end].copy_from_slice(&data[..count]);
        self.nodes[index].len = self.nodes[index].len.max(end);
        Ok(count)
    }

    pub fn truncate(&mut self, path: &str) -> Result<(), VfsError> {
        let index = self.find_index(path).ok_or(VfsError::NotFound)?;
        if self.nodes[index].kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        self.nodes[index].len = 0;
        Ok(())
    }

    pub fn read(&self, path: &str) -> Result<&[u8], VfsError> {
        let node = self.find(path).ok_or(VfsError::NotFound)?;
        if node.kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        Ok(node.data())
    }

    pub fn remove(&mut self, path: &str) -> Result<(), VfsError> {
        let index = self.find_index(path).ok_or(VfsError::NotFound)?;
        if path == "/" {
            return Err(VfsError::InvalidPath);
        }
        if self.nodes[index].kind == NodeKind::Directory
            && self
                .nodes
                .iter()
                .take(self.len)
                .any(|node| direct_child(self.nodes[index].path(), node.path()))
        {
            return Err(VfsError::NotEmpty);
        }
        self.remove_index(index);
        Ok(())
    }

    /// Rename one file without allocating a node or copying then deleting its
    /// payload. Validate everything before changing either name. Persistence
    /// still requires the caller's scoped mutation/commit transaction.
    pub fn rename_file(
        &mut self,
        source: &str,
        target: &str,
        replace: bool,
    ) -> Result<(), VfsError> {
        let source_index = self.find_index(source).ok_or(VfsError::NotFound)?;
        if self.nodes[source_index].kind != NodeKind::File {
            return Err(VfsError::IsDirectory);
        }
        if !crate::path_policy::valid_absolute_path(target) || target == "/" {
            return Err(VfsError::InvalidPath);
        }
        let slash = target.rfind('/').ok_or(VfsError::InvalidPath)?;
        let parent = if slash == 0 { "/" } else { &target[..slash] };
        match self.find(parent) {
            Some(node) if node.kind == NodeKind::Directory => {}
            Some(_) => return Err(VfsError::NotDirectory),
            None => return Err(VfsError::NotFound),
        }
        if let Some(target_index) = self.find_index(target) {
            if target_index != source_index {
                if self.nodes[target_index].kind != NodeKind::File {
                    return Err(VfsError::IsDirectory);
                }
                if !replace {
                    return Err(VfsError::Exists);
                }
                self.nodes[target_index] = self.nodes[source_index];
                self.nodes[target_index].path = FixedText::from_str(target);
                self.remove_index(source_index);
                return Ok(());
            }
        }
        self.nodes[source_index].path = FixedText::from_str(target);
        Ok(())
    }

    fn remove_index(&mut self, index: usize) {
        let mut i = index + 1;
        while i < self.len {
            self.nodes[i - 1] = self.nodes[i];
            i += 1;
        }
        self.len -= 1;
        self.nodes[self.len] = VfsNode::empty();
    }

    pub fn stat(&self, path: &str) -> Result<FixedText, VfsError> {
        let node = self.find(path).ok_or(VfsError::NotFound)?;
        let mut text = FixedText::from_str(node.path());
        text.push_str(" ");
        text.push_str(match node.kind {
            NodeKind::File => "file",
            NodeKind::Directory => "dir",
        });
        text.push_str(" bytes=");
        text.push_u64(node.len() as u64);
        Ok(text)
    }

    pub fn find(&self, path: &str) -> Option<&VfsNode> {
        self.nodes
            .iter()
            .take(self.len)
            .find(|node| eq_ignore_ascii_case(node.path(), path))
    }

    pub fn list_root(&self) -> VfsIter<'_> {
        VfsIter {
            vfs: self,
            index: 0,
        }
    }

    /// Returns one direct child of `directory` by stable insertion-order cursor.
    /// Descendants are deliberately excluded so userspace cannot mistake a
    /// recursive listing for the contents of one directory capability.
    pub fn read_dir_at(
        &self,
        directory: &str,
        cursor: usize,
    ) -> Result<Option<&VfsNode>, VfsError> {
        let parent = self.find(directory).ok_or(VfsError::NotFound)?;
        if parent.kind() != NodeKind::Directory {
            return Err(VfsError::NotDirectory);
        }
        let mut ordinal = 0usize;
        for node in self.nodes.iter().take(self.len) {
            if node.path() == "/" || !direct_child(directory, node.path()) {
                continue;
            }
            if ordinal == cursor {
                return Ok(Some(node));
            }
            ordinal += 1;
        }
        Ok(None)
    }

    pub fn count(&self) -> usize {
        self.len
    }

    fn insert(&mut self, path: &str, kind: NodeKind, data: &[u8]) -> Result<(), VfsError> {
        if kind == NodeKind::File && data.len() > MAX_FILE_BYTES {
            return Err(VfsError::NoSpace);
        }
        if !crate::path_policy::valid_absolute_path(path) {
            return Err(VfsError::InvalidPath);
        }
        if self.find(path).is_some() {
            return Err(VfsError::Exists);
        }
        if path != "/" {
            let slash = path.rfind('/').ok_or(VfsError::InvalidPath)?;
            let parent_path = if slash == 0 { "/" } else { &path[..slash] };
            match self.find(parent_path) {
                Some(parent) if parent.kind == NodeKind::Directory => {}
                Some(_) => return Err(VfsError::NotDirectory),
                None => return Err(VfsError::NotFound),
            }
        }
        if self.len >= MAX_NODES {
            return Err(VfsError::NoSpace);
        }
        let index = self.len;
        self.nodes[index] = VfsNode {
            path: FixedText::from_str(path),
            kind,
            data: [0; MAX_FILE_BYTES],
            len: 0,
        };
        self.len += 1;
        if kind == NodeKind::File {
            self.write_data(index, data)?;
        }
        Ok(())
    }

    fn write_data(&mut self, index: usize, data: &[u8]) -> Result<(), VfsError> {
        if data.len() > MAX_FILE_BYTES {
            return Err(VfsError::NoSpace);
        }
        for (offset, byte) in data.iter().enumerate() {
            self.nodes[index].data[offset] = *byte;
        }
        self.nodes[index].len = data.len();
        Ok(())
    }

    fn find_index(&self, path: &str) -> Option<usize> {
        self.nodes
            .iter()
            .take(self.len)
            .position(|node| eq_ignore_ascii_case(node.path(), path))
    }
}

impl Default for RamVfs {
    fn default() -> Self {
        Self::new()
    }
}

pub struct VfsIter<'a> {
    vfs: &'a RamVfs,
    index: usize,
}

impl<'a> Iterator for VfsIter<'a> {
    type Item = &'a VfsNode;

    fn next(&mut self) -> Option<Self::Item> {
        while self.index < self.vfs.len {
            let node = &self.vfs.nodes[self.index];
            self.index += 1;
            if node.path() != "/" {
                return Some(node);
            }
        }
        None
    }
}

fn eq_ignore_ascii_case(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .all(|(left, right)| left.eq_ignore_ascii_case(&right))
}

fn direct_child(directory: &str, candidate: &str) -> bool {
    let remainder = if directory == "/" {
        candidate.strip_prefix('/')
    } else {
        candidate
            .get(directory.len()..)
            .filter(|_| {
                candidate
                    .get(..directory.len())
                    .is_some_and(|prefix| eq_ignore_ascii_case(prefix, directory))
            })
            .and_then(|suffix| suffix.strip_prefix('/'))
    };
    remainder.is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vfs_create_write_read_delete() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.write("/hello.txt", b"hello").unwrap();
        vfs.append("/hello.txt", b" world").unwrap();
        assert_eq!(vfs.read("/HELLO.TXT").unwrap(), b"hello world");
        assert!(vfs
            .stat("/hello.txt")
            .unwrap()
            .as_str()
            .contains("bytes=11"));
        vfs.remove("/hello.txt").unwrap();
        assert_eq!(vfs.read("/hello.txt"), Err(VfsError::NotFound));
        assert_eq!(vfs.touch("/missing/file.txt"), Err(VfsError::NotFound));
    }

    #[test]
    fn vfs_lists_seeded_files() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.seed_file("README.TXT", b"ok");
        assert_eq!(vfs.list_root().count(), 1);
    }

    #[test]
    fn directory_cursor_lists_only_direct_children() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.seed_file("README.TXT", b"ok");
        vfs.mkdir("/USER").unwrap();
        vfs.write("/USER/NOTE.TXT", b"hello").unwrap();

        assert_eq!(
            vfs.read_dir_at("/", 0).unwrap().unwrap().path(),
            "/README.TXT"
        );
        assert_eq!(vfs.read_dir_at("/", 1).unwrap().unwrap().path(), "/USER");
        assert!(vfs.read_dir_at("/", 2).unwrap().is_none());
        assert_eq!(
            vfs.read_dir_at("/user", 0).unwrap().unwrap().path(),
            "/USER/NOTE.TXT"
        );
        assert!(matches!(
            vfs.read_dir_at("/README.TXT", 0),
            Err(VfsError::NotDirectory)
        ));
    }

    #[test]
    fn remove_rejects_non_empty_directories() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.mkdir("/USER").unwrap();
        vfs.mkdir("/USER/DOCS").unwrap();
        vfs.write("/USER/DOCS/NOTE.TXT", b"hello").unwrap();

        assert_eq!(vfs.remove("/USER/DOCS"), Err(VfsError::NotEmpty));
        assert_eq!(vfs.read("/USER/DOCS/NOTE.TXT"), Ok(&b"hello"[..]));
        vfs.remove("/USER/DOCS/NOTE.TXT").unwrap();
        vfs.remove("/USER/DOCS").unwrap();
        assert!(vfs.find("/USER/DOCS").is_none());
    }

    #[test]
    fn offset_writes_overwrite_extend_and_reject_holes() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.write("/note.txt", b"hello").unwrap();
        assert_eq!(vfs.write_at("/note.txt", 2, b"YY"), Ok(2));
        assert_eq!(vfs.write_at("/note.txt", 5, b"!"), Ok(1));
        assert_eq!(vfs.read("/note.txt"), Ok(&b"heYYo!"[..]));
        assert_eq!(
            vfs.write_at("/note.txt", 7, b"gap"),
            Err(VfsError::InvalidOffset)
        );
        vfs.truncate("/note.txt").unwrap();
        assert_eq!(vfs.read("/note.txt"), Ok(&b""[..]));
        assert_eq!(vfs.write_at("/note.txt", 0, b"new"), Ok(3));
        assert_eq!(vfs.read("/note.txt"), Ok(&b"new"[..]));
    }

    #[test]
    fn short_writes_exhaust_and_reclaim_file_quota() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.write("/file", &[b'a'; MAX_FILE_BYTES - 2]).unwrap();
        assert_eq!(vfs.write_at("/file", MAX_FILE_BYTES - 2, b"xyz"), Ok(2));
        assert_eq!(&vfs.read("/file").unwrap()[MAX_FILE_BYTES - 2..], b"xy");
        let full = vfs.read("/file").unwrap().to_vec();
        assert_eq!(
            vfs.write_at("/file", MAX_FILE_BYTES, b"z"),
            Err(VfsError::NoSpace)
        );
        assert_eq!(vfs.write_at("/file", MAX_FILE_BYTES, b""), Ok(0));
        assert_eq!(
            vfs.write_at("/file", usize::MAX, b"z"),
            Err(VfsError::InvalidOffset)
        );
        assert_eq!(vfs.read("/file").unwrap(), full);
        // A full file still permits overwrite without allocating more bytes.
        assert_eq!(vfs.write_at("/file", 0, b"b"), Ok(1));
        assert_eq!(vfs.write_at("/", 0, b"x"), Err(VfsError::IsDirectory));
        assert_eq!(vfs.write_at("/missing", 0, b"x"), Err(VfsError::NotFound));
        vfs.truncate("/file").unwrap();
        assert_eq!(
            vfs.write_at("/file", 0, &[7; MAX_FILE_BYTES + 1]),
            Ok(MAX_FILE_BYTES)
        );
        assert_eq!(vfs.read("/file").unwrap(), &[7; MAX_FILE_BYTES]);
    }

    #[test]
    fn every_file_cursor_preserves_binary_prefix_and_reports_quota_progress() {
        let original = core::array::from_fn::<_, MAX_FILE_BYTES, _>(|i| (i % 251) as u8);
        let input = [0xff; MAX_FILE_BYTES + 1];
        let mut vfs = RamVfs::new();
        vfs.init_root();
        for start in 0..=MAX_FILE_BYTES {
            for requested in [0, 1, 2, 127, 128, MAX_FILE_BYTES + 1] {
                vfs.write("/file", &original).unwrap();
                let result = vfs.write_at("/file", start, &input[..requested]);
                let remaining = MAX_FILE_BYTES - start;
                if remaining == 0 && requested != 0 {
                    assert_eq!(result, Err(VfsError::NoSpace));
                    assert_eq!(vfs.read("/file").unwrap(), original);
                } else {
                    let count = result.unwrap();
                    assert_eq!(count, requested.min(remaining));
                    let bytes = vfs.read("/file").unwrap();
                    assert_eq!(&bytes[..start], &original[..start]);
                    assert_eq!(&bytes[start..start + count], &input[..count]);
                    assert_eq!(&bytes[start + count..], &original[start + count..]);
                }
                assert_eq!(vfs.count(), 2);
            }
        }
        vfs.remove("/file").unwrap();
        assert_eq!(vfs.count(), 1);
        vfs.touch("/file").unwrap();
        assert_eq!(vfs.read("/file").unwrap(), b"");
        assert_eq!(vfs.write_at("/file", 0, &input), Ok(MAX_FILE_BYTES));
    }

    #[test]
    fn namespace_quota_denial_preserves_files_and_remove_reclaims_slot() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        for index in 1..MAX_NODES {
            vfs.write(&std::format!("/f{index}"), &[index as u8])
                .unwrap();
        }
        assert_eq!(vfs.touch("/overflow"), Err(VfsError::NoSpace));
        assert_eq!(vfs.mkdir("/overflow"), Err(VfsError::NoSpace));
        assert_eq!(vfs.count(), MAX_NODES);
        for index in 1..MAX_NODES {
            assert_eq!(
                vfs.read(&std::format!("/f{index}")).unwrap(),
                &[index as u8]
            );
        }
        vfs.remove("/f1").unwrap();
        vfs.touch("/replacement").unwrap();
        assert_eq!(vfs.read("/replacement").unwrap(), b"");
        assert_eq!(vfs.count(), MAX_NODES);
    }

    #[test]
    fn oversized_file_operations_preserve_existing_data_and_namespace() {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.write("/note.txt", b"kept").unwrap();
        let too_large = [0xa5; MAX_FILE_BYTES + 1];
        let before = vfs.list_root().count();

        assert_eq!(vfs.write("/note.txt", &too_large), Err(VfsError::NoSpace));
        assert_eq!(vfs.write("/new.txt", &too_large), Err(VfsError::NoSpace));
        assert_eq!(vfs.append("/new.txt", &too_large), Err(VfsError::NoSpace));
        assert_eq!(vfs.read("/note.txt"), Ok(&b"kept"[..]));
        assert!(vfs.find("/new.txt").is_none());
        assert_eq!(vfs.list_root().count(), before);
    }
}
