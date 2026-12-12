use crate::console_text::FixedText;

pub const MAX_NODES: usize = 32;
// Inline GFS2 v3 and bounded line editor limits.
pub const MAX_FILE_BYTES: usize = 8192;
pub const LARGE_FILE_BYTES: usize = 1048576;
pub const LARGE_USER_BYTES: usize = 2 << 20;
pub const LARGE_ARENA_BYTES: usize = LARGE_USER_BYTES + 4096;
pub const MAX_USER_BYTES: usize = 17 * 1024;
// Leave room for initrd and system files outside the persisted namespace.
const ARENA_BYTES: usize = MAX_USER_BYTES + 4096;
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
struct Node {
    path: FixedText,
    kind: NodeKind,
    offset: usize,
    len: usize,
}

impl Node {
    const fn empty() -> Self {
        Self {
            path: FixedText::empty(),
            kind: NodeKind::File,
            offset: 0,
            len: 0,
        }
    }
    fn path(&self) -> &str {
        self.path.as_str()
    }
}

/// A view cannot outlive the packed data or survive a mutation.
#[derive(Clone, Copy)]
pub struct VfsNode<'a> {
    path: &'a str,
    kind: NodeKind,
    data: &'a [u8],
}

impl<'a> VfsNode<'a> {
    pub fn path(&self) -> &'a str {
        self.path
    }

    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    pub fn data(&self) -> &'a [u8] {
        self.data
    }
}

struct Arena {
    inline: [u8; ARENA_BYTES],
    extended: Option<&'static mut [u8; LARGE_ARENA_BYTES]>,
}

impl core::ops::Deref for Arena {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match &self.extended {
            Some(bytes) => &bytes[..],
            None => &self.inline,
        }
    }
}

impl core::ops::DerefMut for Arena {
    fn deref_mut(&mut self) -> &mut [u8] {
        match &mut self.extended {
            Some(bytes) => &mut bytes[..],
            None => &mut self.inline,
        }
    }
}

pub struct RamVfs {
    nodes: [Node; MAX_NODES],
    len: usize,
    bytes: Arena,
    used: usize,
}

impl RamVfs {
    pub const fn new() -> Self {
        Self {
            nodes: [Node::empty(); MAX_NODES],
            len: 0,
            bytes: Arena {
                inline: [0; ARENA_BYTES],
                extended: None,
            },
            used: 0,
        }
    }

    /// The storage owner supplies exclusive static backing. No multi-MiB
    /// arrays travel through a kernel stack frame, even during rollback.
    pub fn extend(&mut self, bytes: &'static mut [u8; LARGE_ARENA_BYTES]) {
        bytes[..self.used].copy_from_slice(&self.bytes[..self.used]);
        self.bytes.extended = Some(bytes);
    }

    pub fn clear(&mut self) {
        self.bytes[..self.used].fill(0);
        self.used = 0;
        self.len = 0;
        self.nodes.fill(Node::empty());
    }

    pub fn file_limit(&self) -> usize {
        if self.bytes.extended.is_some() {
            LARGE_FILE_BYTES
        } else {
            MAX_FILE_BYTES
        }
    }

    pub fn user_limit(&self) -> usize {
        if self.bytes.extended.is_some() {
            LARGE_USER_BYTES
        } else {
            MAX_USER_BYTES
        }
    }

    pub fn copy_from(&mut self, source: &Self) {
        self.nodes.copy_from_slice(&source.nodes);
        self.len = source.len;
        self.bytes[..source.used].copy_from_slice(&source.bytes[..source.used]);
        self.used = source.used;
    }

    fn view<'a>(&'a self, node: &'a Node) -> VfsNode<'a> {
        VfsNode {
            path: node.path(),
            kind: node.kind,
            data: &self.bytes[node.offset..node.offset + node.len],
        }
    }

    pub fn user_bytes(&self) -> usize {
        self.nodes[..self.len]
            .iter()
            .filter(|node| crate::path_policy::is_user_writable_path(node.path()))
            .map(|node| node.len)
            .sum()
    }

    fn free_for(&self, path: &str) -> usize {
        if crate::path_policy::is_user_writable_path(path) {
            self.user_free()
        } else {
            self.bytes.len() - self.used
        }
    }

    fn user_free(&self) -> usize {
        (self.bytes.len() - self.used).min(self.user_limit() - self.user_bytes())
    }

    pub fn space_report(&self) -> FixedText {
        let mut text = FixedText::from_str("/USER used=");
        text.push_u64(self.user_bytes() as u64);
        text.push_str(" free=");
        text.push_u64(self.user_free() as u64);
        text.push_str(" file_limit=");
        text.push_u64(self.file_limit() as u64);
        text.push_str(" free_nodes=");
        text.push_u64((MAX_NODES - self.len) as u64);
        text
    }

    // Node order is also extent order, including empty files and directories.
    // Callers check both quotas before moving any bytes.
    fn resize(&mut self, index: usize, len: usize) {
        let old = self.nodes[index].len;
        if old == len {
            return;
        }
        let start = self.nodes[index].offset;
        let used = self.used - old + len;
        self.bytes.copy_within(start + old..self.used, start + len);
        if used < self.used {
            self.bytes[used..self.used].fill(0);
        }
        for node in &mut self.nodes[index + 1..self.len] {
            node.offset = node.offset - old + len;
        }
        self.used = used;
        self.nodes[index].len = len;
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
        if data.len() > self.file_limit() {
            return Err(VfsError::NoSpace);
        }
        if let Some(index) = self.find_index(path) {
            if self.nodes[index].kind == NodeKind::Directory {
                return Err(VfsError::IsDirectory);
            }
            if data.len() > self.nodes[index].len + self.free_for(path) {
                return Err(VfsError::NoSpace);
            }
            self.resize(index, data.len());
            let start = self.nodes[index].offset;
            self.bytes[start..start + data.len()].copy_from_slice(data);
            Ok(())
        } else {
            self.insert(path, NodeKind::File, data)
        }
    }

    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<(), VfsError> {
        if data.len() > self.file_limit() {
            return Err(VfsError::NoSpace);
        }
        let Some(index) = self.find_index(path) else {
            return self.insert(path, NodeKind::File, data);
        };
        let node = &self.nodes[index];
        if node.kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        if data.len() > (self.file_limit() - node.len).min(self.free_for(path)) {
            return Err(VfsError::NoSpace);
        }
        let start = node.offset + node.len;
        self.resize(index, node.len + data.len());
        self.bytes[start..start + data.len()].copy_from_slice(data);
        Ok(())
    }

    /// Write the largest prefix that fits both quotas. A nonempty write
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
        let limit = self
            .file_limit()
            .min(self.nodes[index].len + self.free_for(path));
        let count = data.len().min(limit - offset);
        if count == 0 && !data.is_empty() {
            return Err(VfsError::NoSpace);
        }
        let end = offset + count;
        if end > self.nodes[index].len {
            self.resize(index, end);
        }
        let start = self.nodes[index].offset + offset;
        self.bytes[start..start + count].copy_from_slice(&data[..count]);
        Ok(count)
    }

    /// Replace a byte range in place. Enlarge before sliding right and
    /// shrink after sliding left so the next file is never overwritten.
    pub(crate) fn splice(
        &mut self,
        path: &str,
        start: usize,
        end: usize,
        text: &[u8],
    ) -> Result<(), VfsError> {
        let index = self.find_index(path).ok_or(VfsError::NotFound)?;
        let old = self.read(path)?.len();
        if start > end || end > old {
            return Err(VfsError::InvalidOffset);
        }
        let len = (old - (end - start))
            .checked_add(text.len())
            .ok_or(VfsError::NoSpace)?;
        if len > self.file_limit() || len > old + self.free_for(path) {
            return Err(VfsError::NoSpace);
        }
        let base = self.nodes[index].offset;
        if len > old {
            self.resize(index, len);
        }
        self.bytes
            .copy_within(base + end..base + old, base + start + text.len());
        self.bytes[base + start..base + start + text.len()].copy_from_slice(text);
        if len < old {
            self.resize(index, len);
        }
        Ok(())
    }

    /// Full-file copy within a single rollback transaction. Resizing the
    /// target can relocate the source, so fetch offsets only after resize.
    pub fn copy_file(&mut self, source: &str, target: &str) -> Result<(), VfsError> {
        let from = self.find_index(source).ok_or(VfsError::NotFound)?;
        let size = self.read(source)?.len();
        let to = match self.find_index(target) {
            Some(i) if i == from => return Ok(()),
            Some(i) => {
                if self.nodes[i].kind != NodeKind::File {
                    return Err(VfsError::IsDirectory);
                }
                if size > self.nodes[i].len + self.free_for(target) {
                    return Err(VfsError::NoSpace);
                }
                i
            }
            None => {
                if size > self.free_for(target) {
                    return Err(VfsError::NoSpace);
                }
                self.insert(target, NodeKind::File, &[])?;
                self.len - 1
            }
        };
        self.resize(to, size);
        let start = self.nodes[from].offset;
        self.bytes
            .copy_within(start..start + size, self.nodes[to].offset);
        Ok(())
    }

    pub fn truncate(&mut self, path: &str) -> Result<(), VfsError> {
        let index = self.find_index(path).ok_or(VfsError::NotFound)?;
        if self.nodes[index].kind == NodeKind::Directory {
            return Err(VfsError::IsDirectory);
        }
        self.resize(index, 0);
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
        let parent_index = self.find_index(parent).ok_or(VfsError::NotFound)?;
        if self.nodes[parent_index].kind != NodeKind::Directory {
            return Err(VfsError::NotDirectory);
        }
        let target_index = self.find_index(target).filter(|&i| i != source_index);
        if let Some(i) = target_index {
            if self.nodes[i].kind != NodeKind::File {
                return Err(VfsError::IsDirectory);
            }
            if !replace {
                return Err(VfsError::Exists);
            }
        }
        if crate::path_policy::is_user_writable_path(target)
            && !crate::path_policy::is_user_writable_path(source)
            && self.nodes[source_index].len
                > self.user_limit() - self.user_bytes()
                    + target_index.map_or(0, |i| self.nodes[i].len)
        {
            return Err(VfsError::NoSpace);
        }
        self.nodes[source_index].path = FixedText::from_str(target);
        // Preserve replacement order. A new name below a later directory
        // must also follow that directory in the ordered GFS2 snapshot.
        if let Some(i) = target_index {
            self.remove_index(i);
            self.move_node(
                source_index - usize::from(i < source_index),
                i - usize::from(source_index < i),
            );
        } else if parent_index > source_index {
            self.move_node(source_index, self.len - 1);
        }
        Ok(())
    }

    fn move_node(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let first = from.min(to);
        let last = from.max(to);
        let mut offset = self.nodes[first].offset;
        let end = self.nodes[last].offset + self.nodes[last].len;
        let len = self.nodes[from].len;
        let nodes = &mut self.nodes[first..=last];
        if from < to {
            self.bytes[offset..end].rotate_left(len);
            nodes.rotate_left(1);
        } else {
            self.bytes[offset..end].rotate_right(len);
            nodes.rotate_right(1);
        }
        for node in nodes {
            node.offset = offset;
            offset += node.len;
        }
    }

    fn remove_index(&mut self, index: usize) {
        self.resize(index, 0);
        let mut i = index + 1;
        while i < self.len {
            self.nodes[i - 1] = self.nodes[i];
            i += 1;
        }
        self.len -= 1;
        self.nodes[self.len] = Node::empty();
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

    pub fn find(&self, path: &str) -> Option<VfsNode<'_>> {
        self.nodes
            .iter()
            .take(self.len)
            .find(|node| eq_ignore_ascii_case(node.path(), path))
            .map(|node| self.view(node))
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
    ) -> Result<Option<VfsNode<'_>>, VfsError> {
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
                return Ok(Some(self.view(node)));
            }
            ordinal += 1;
        }
        Ok(None)
    }

    /// Undo an unpublished import that only appended new nodes.
    pub(crate) fn discard_import(&mut self, count: usize) {
        while self.len > count {
            self.remove_index(self.len - 1);
        }
    }

    pub fn count(&self) -> usize {
        self.len
    }

    fn insert(&mut self, path: &str, kind: NodeKind, data: &[u8]) -> Result<(), VfsError> {
        if kind == NodeKind::File && data.len() > self.file_limit() {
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
        if self.len >= MAX_NODES || data.len() > self.free_for(path) {
            return Err(VfsError::NoSpace);
        }
        self.nodes[self.len] = Node {
            path: FixedText::from_str(path),
            kind,
            offset: self.used,
            len: data.len(),
        };
        self.bytes[self.used..self.used + data.len()].copy_from_slice(data);
        self.used += data.len();
        self.len += 1;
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
    type Item = VfsNode<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.index < self.vfs.len {
            let node = &self.vfs.nodes[self.index];
            self.index += 1;
            if node.path() != "/" {
                return Some(self.vfs.view(node));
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
    fn shared_quota_and_compaction_preserve_neighbors() {
        let mut fs = RamVfs::new();
        fs.init_root();
        fs.mkdir("/USER").unwrap();
        fs.write("/USER/A", &[1; MAX_FILE_BYTES]).unwrap();
        fs.touch("/USER/EMPTY").unwrap();
        fs.write("/USER/B", &[2; MAX_FILE_BYTES]).unwrap();
        fs.write("/STATUS", b"system").unwrap();
        fs.write("/user/C", &[3; 1022]).unwrap();
        assert_eq!(fs.write_at("/user/empty", 0, b"abc"), Ok(2));
        assert_eq!(fs.user_bytes(), MAX_USER_BYTES);
        assert!(fs.space_report().as_str().contains("used=17408 free=0 "));
        assert_eq!(fs.write("/USER/C", &[4; 1023]), Err(VfsError::NoSpace));
        assert_eq!(fs.append("/USER/new", b"x"), Err(VfsError::NoSpace));
        assert!(fs.find("/USER/new").is_none());
        assert_eq!(
            fs.rename_file("/STATUS", "/USER/EMPTY", true),
            Err(VfsError::NoSpace)
        );
        assert_eq!(fs.write_at("/USER/C", 1021, b"xy"), Ok(1));
        assert_eq!(fs.read("/USER/C").unwrap()[1021], b'x');
        fs.write("/USER/A", b"ok").unwrap();
        fs.append("/USER/EMPTY", &[5; 8190]).unwrap();
        assert_eq!(&fs.read("/USER/EMPTY").unwrap()[..2], b"ab");
        assert_eq!(fs.read("/USER/B").unwrap(), &[2; MAX_FILE_BYTES]);
        fs.rename_file("/USER/B", "/USER/A", true).unwrap();
        assert_eq!(fs.read("/USER/A").unwrap(), &[2; MAX_FILE_BYTES]);
        fs.rename_file("/USER/EMPTY", "/USER/C", true).unwrap();
        assert_eq!(&fs.read("/USER/C").unwrap()[2..], &[5; 8190]);
        fs.truncate("/USER/A").unwrap();
        fs.remove("/USER/C").unwrap();
        assert_eq!(fs.user_bytes(), 0);
        assert_eq!(fs.read("/STATUS").unwrap(), b"system");
    }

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
