//! Bounded file-tool components over the real RAM VFS and byte-stream reader.
//!
//! These grant no pathname authority. Callers admit paths/rights and publish
//! `FileBuffer::write_to` or `RamVfs::rename_file` inside the existing scoped
//! VFS mutation/commit adapter. A RAM success is not a storage acknowledgement.
use crate::{
    stream::StreamError,
    vfs::{NodeKind, RamVfs, VfsError, MAX_FILE_BYTES, MAX_NODES},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolError {
    Vfs(VfsError),
    Stream(StreamError),
    NoSpace,
    InvalidCount,
    Incomplete,
    Canceled,
    InvalidText,
    InvalidLine,
}

/// Owned staging only: no temporary namespace entry or open handle to reclaim.
pub struct FileBuffer {
    bytes: [u8; MAX_FILE_BYTES],
    len: usize,
}

impl FileBuffer {
    fn empty() -> Self {
        Self {
            bytes: [0; MAX_FILE_BYTES],
            len: 0,
        }
    }

    pub fn data(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Replace/create in RAM in one operation. On error the old destination is
    /// unchanged. The caller must commit before acknowledging the replacement.
    pub fn write_to(self, vfs: &mut RamVfs, target: &str) -> Result<(), VfsError> {
        vfs.write(target, self.data())
    }
}

/// Immutable file bytes remain borrowed through collection, preventing a VFS
/// writer from changing the source between short reads. Release before publish.
pub struct FileReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> FileReader<'a> {
    pub fn open(vfs: &'a RamVfs, path: &str) -> Result<Self, VfsError> {
        Ok(Self {
            bytes: vfs.read(path)?,
            offset: 0,
        })
    }

    pub fn read(&mut self, output: &mut [u8]) -> Result<usize, StreamError> {
        let count = output.len().min(self.bytes.len() - self.offset);
        output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CopyProgress {
    pub bytes: usize,
    pub complete: bool,
}

/// One bounded read per poll. The read callback can be FileReader::read or a
/// real StreamPool::read with its owner's registry. WouldBlock is retried; zero
/// is drained EOF. Errors/cancel discard staging and permanently retire the job.
/// Input streams are consumed; cancellation cannot rewind their bytes. Callers
/// retain ownership of input handles and readiness registrations.
pub struct CopyJob {
    buffer: FileBuffer,
    state: Result<bool, ToolError>,
}

impl Default for CopyJob {
    fn default() -> Self {
        Self::new()
    }
}

impl CopyJob {
    pub fn new() -> Self {
        Self {
            buffer: FileBuffer::empty(),
            state: Ok(false),
        }
    }

    pub fn poll(
        &mut self,
        read: impl FnOnce(&mut [u8]) -> Result<usize, StreamError>,
    ) -> Result<CopyProgress, ToolError> {
        if self.state? {
            return Ok(self.progress());
        }
        // A one-byte probe at the quota distinguishes exact-capacity EOF from
        // oversized input without ever exposing a short destination file.
        let mut chunk = [0; 32];
        let limit = chunk.len().min((MAX_FILE_BYTES - self.buffer.len).max(1));
        match read(&mut chunk[..limit]) {
            Err(StreamError::WouldBlock) => {}
            Err(error) => return self.fail(ToolError::Stream(error)),
            Ok(count) if count > limit => return self.fail(ToolError::InvalidCount),
            Ok(0) => self.state = Ok(true),
            Ok(count) => {
                if count > MAX_FILE_BYTES - self.buffer.len {
                    return self.fail(ToolError::NoSpace);
                }
                let end = self.buffer.len + count;
                self.buffer.bytes[self.buffer.len..end].copy_from_slice(&chunk[..count]);
                self.buffer.len = end;
            }
        }
        Ok(self.progress())
    }

    pub fn progress(&self) -> CopyProgress {
        CopyProgress {
            bytes: self.buffer.len,
            complete: self.state == Ok(true),
        }
    }

    pub fn cancel(&mut self) {
        let _ = self.fail(ToolError::Canceled);
    }

    pub fn finish(self) -> Result<FileBuffer, ToolError> {
        match self.state? {
            true => Ok(self.buffer),
            false => Err(ToolError::Incomplete),
        }
    }

    fn fail(&mut self, error: ToolError) -> Result<CopyProgress, ToolError> {
        self.buffer.bytes.fill(0);
        self.buffer.len = 0;
        self.state = Err(error);
        Err(error)
    }
}

/// Printable ASCII plus LF. No interpretation of terminal escapes or UTF-8.
pub struct TextEditor {
    buffer: FileBuffer,
}

fn valid_text(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|b| *b == b'\n' || (b' '..=b'~').contains(b))
}

impl TextEditor {
    pub fn open(vfs: &RamVfs, path: &str) -> Result<Self, ToolError> {
        let data = vfs.read(path).map_err(ToolError::Vfs)?;
        if data.len() > MAX_FILE_BYTES {
            return Err(ToolError::NoSpace);
        }
        if !valid_text(data) {
            return Err(ToolError::InvalidText);
        }
        let mut buffer = FileBuffer::empty();
        buffer.bytes[..data.len()].copy_from_slice(data);
        buffer.len = data.len();
        Ok(Self { buffer })
    }

    pub fn data(&self) -> &[u8] {
        self.buffer.data()
    }

    /// One-based lines; a final LF terminates its line without adding a phantom
    /// empty line. Replacing preserves that line's original LF, if present.
    pub fn replace_line(&mut self, line: usize, text: &[u8]) -> Result<(), ToolError> {
        if !valid_text(text) || text.contains(&b'\n') {
            return Err(ToolError::InvalidText);
        }
        let (start, end) = self.line_range(line)?;
        let content_end = if self.buffer.bytes[end - 1] == b'\n' {
            end - 1
        } else {
            end
        };
        self.replace_range(start, content_end, text)
    }

    pub fn delete_line(&mut self, line: usize) -> Result<(), ToolError> {
        let (start, end) = self.line_range(line)?;
        self.replace_range(start, end, &[])
    }

    pub fn append_line(&mut self, text: &[u8]) -> Result<(), ToolError> {
        if !valid_text(text) || text.contains(&b'\n') {
            return Err(ToolError::InvalidText);
        }
        let separator = !self.data().is_empty() && self.data().last() != Some(&b'\n');
        let available = MAX_FILE_BYTES - self.buffer.len;
        if text
            .len()
            .checked_add(1 + usize::from(separator))
            .is_none_or(|n| n > available)
        {
            return Err(ToolError::NoSpace);
        }
        if separator {
            self.buffer.bytes[self.buffer.len] = b'\n';
            self.buffer.len += 1;
        }
        let end = self.buffer.len + text.len();
        self.buffer.bytes[self.buffer.len..end].copy_from_slice(text);
        self.buffer.bytes[end] = b'\n';
        self.buffer.len = end + 1;
        Ok(())
    }

    pub fn finish(self) -> FileBuffer {
        self.buffer
    }

    fn line_range(&self, line: usize) -> Result<(usize, usize), ToolError> {
        let mut start = 0;
        let mut number = 1;
        while start < self.buffer.len {
            let end = self.data()[start..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(self.buffer.len, |offset| start + offset + 1);
            if number == line {
                return Ok((start, end));
            }
            number += 1;
            start = end;
        }
        Err(ToolError::InvalidLine)
    }

    fn replace_range(&mut self, start: usize, end: usize, text: &[u8]) -> Result<(), ToolError> {
        let retained = self.buffer.len - (end - start);
        if text.len() > MAX_FILE_BYTES - retained {
            return Err(ToolError::NoSpace);
        }
        self.buffer
            .bytes
            .copy_within(end..self.buffer.len, start + text.len());
        self.buffer.bytes[start..start + text.len()].copy_from_slice(text);
        self.buffer.len = retained + text.len();
        self.buffer.bytes[self.buffer.len..].fill(0);
        Ok(())
    }
}

/// Incremental sanitized viewing; LF remains a line boundary. All other
/// controls/non-ASCII display as '?', including ESC, CR, DEL and invalid UTF-8.
pub struct TextView<'a>(FileReader<'a>);

impl<'a> TextView<'a> {
    pub fn open(vfs: &'a RamVfs, path: &str) -> Result<Self, VfsError> {
        FileReader::open(vfs, path).map(Self)
    }

    pub fn read(&mut self, output: &mut [u8]) -> usize {
        let count = self.0.read(output).unwrap_or(0);
        for byte in &mut output[..count] {
            if *byte != b'\n' && !(b' '..=b'~').contains(byte) {
                *byte = b'?';
            }
        }
        count
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    pub nodes: usize,
    pub node_limit: usize,
    pub file_bytes: usize,
    pub per_file_limit: usize,
}

impl Usage {
    /// RAM namespace quotas, not free disk sectors or a durability diagnostic.
    pub fn read(vfs: &RamVfs) -> Self {
        Self {
            nodes: vfs.count(),
            node_limit: MAX_NODES,
            file_bytes: vfs
                .list_root()
                .filter(|n| n.kind() == NodeKind::File)
                .map(|n| n.len())
                .sum(),
            per_file_limit: vfs.file_limit(),
        }
    }
}

#[cfg(test)]
#[path = "file_tools_tests.rs"]
mod tests;
