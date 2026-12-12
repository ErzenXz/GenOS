//! Bounded, single-publication file commands. Process-owned directory scope is
//! supplied by the runtime; every traversal is checked against the real VFS.
use crate::{
    console_text::FixedText,
    path_policy::{is_user_writable_path, DirectoryScope},
    vfs::{NodeKind, RamVfs, VfsError, LARGE_FILE_BYTES},
};
use genos_abi::{
    USER_FILE_TOOL_APPEND, USER_FILE_TOOL_COPY, USER_FILE_TOOL_DELETE, USER_FILE_TOOL_MOVE,
    USER_FILE_TOOL_REPLACE,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Command {
    pub operation: u64,
    pub source: FixedText,
    pub argument: FixedText,
    pub line: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Effect {
    pub source: FixedText,
    pub target: FixedText,
    pub moved: bool,
}

impl Command {
    /// Validate raw copied bytes before converting to FixedText (which otherwise
    /// sanitizes non-ASCII). An empty argument is valid for empty edited lines.
    pub fn from_bytes(operation: u64, source: &[u8], argument: &[u8], line: u64) -> Option<Self> {
        if source.is_empty()
            || source.len() > genos_abi::USER_PATH_MAX
            || argument.len() > genos_abi::USER_CONSOLE_TEXT_MAX
            || !source
                .iter()
                .chain(argument)
                .all(|b| (b' '..=b'~').contains(b))
        {
            return None;
        }
        let valid = match operation {
            USER_FILE_TOOL_COPY | USER_FILE_TOOL_MOVE => {
                !argument.is_empty() && argument.len() <= genos_abi::USER_PATH_MAX && line == 0
            }
            USER_FILE_TOOL_REPLACE => (1..=LARGE_FILE_BYTES as u64).contains(&line),
            USER_FILE_TOOL_APPEND => line == 0,
            USER_FILE_TOOL_DELETE => {
                argument.is_empty() && (1..=LARGE_FILE_BYTES as u64).contains(&line)
            }
            _ => false,
        };
        valid.then(|| Self {
            operation,
            source: FixedText::from_str(core::str::from_utf8(source).expect("validated ASCII")),
            argument: FixedText::from_str(core::str::from_utf8(argument).expect("validated ASCII")),
            line,
        })
    }

    /// Validate both traversals before selecting the destination volume.
    pub fn resolve(
        self,
        scope: DirectoryScope,
        directory: impl Fn(&str) -> bool,
    ) -> Result<Effect, VfsError> {
        if Self::from_bytes(
            self.operation,
            self.source.as_str().as_bytes(),
            self.argument.as_str().as_bytes(),
            self.line,
        ) != Some(self)
        {
            return Err(VfsError::InvalidPath);
        }
        let resolve = |input: FixedText| {
            scope
                .resolve(input.as_str(), &directory)
                .ok_or(VfsError::InvalidPath)
        };
        let source = resolve(self.source)?;
        let target = if matches!(self.operation, USER_FILE_TOOL_COPY | USER_FILE_TOOL_MOVE) {
            resolve(self.argument)?
        } else {
            source
        };
        Ok(Effect {
            source,
            target,
            moved: self.operation == USER_FILE_TOOL_MOVE,
        })
    }

    /// No process can run between reading and publishing this bounded command.
    /// The caller must check request liveness and storage quarantine first and
    /// execute this inside the scoped snapshot/commit adapter. An Err has made
    /// no namespace change. Success here alone is not a save acknowledgement.
    pub fn apply(self, vfs: &mut RamVfs, scope: DirectoryScope) -> Result<Effect, VfsError> {
        let effect = self.resolve(scope, |path| {
            vfs.find(path)
                .is_some_and(|n| n.kind() == NodeKind::Directory)
        })?;
        let Effect { source, target, .. } = effect;
        if !is_user_writable_path(target.as_str())
            || (self.operation == USER_FILE_TOOL_MOVE && !is_user_writable_path(source.as_str()))
        {
            return Err(VfsError::InvalidPath);
        }
        match self.operation {
            USER_FILE_TOOL_COPY => vfs.copy_file(source.as_str(), target.as_str())?,
            USER_FILE_TOOL_MOVE => vfs.rename_file(source.as_str(), target.as_str(), true)?,
            _ => {
                let path = source.as_str();
                let data = vfs.read(path)?;
                if !data
                    .iter()
                    .all(|&b| b == b'\n' || (b' '..=b'~').contains(&b))
                {
                    return Err(VfsError::InvalidPath);
                }
                let text = self.argument.as_str().as_bytes();
                if self.operation == USER_FILE_TOOL_APPEND {
                    let mut line = [0; genos_abi::USER_CONSOLE_TEXT_MAX + 2];
                    let sep = usize::from(!data.is_empty() && !data.ends_with(b"\n"));
                    line[0] = b'\n';
                    line[sep..sep + text.len()].copy_from_slice(text);
                    line[sep + text.len()] = b'\n';
                    vfs.append(path, &line[..sep + text.len() + 1])?;
                } else {
                    let mut start = 0;
                    let mut lines = data.split_inclusive(|&b| b == b'\n');
                    for _ in 1..self.line {
                        start += lines.next().ok_or(VfsError::InvalidPath)?.len();
                    }
                    let line = lines.next().ok_or(VfsError::InvalidPath)?;
                    let preserve_lf =
                        self.operation == USER_FILE_TOOL_REPLACE && line.ends_with(b"\n");
                    vfs.splice(
                        path,
                        start,
                        start + line.len() - usize::from(preserve_lf),
                        text,
                    )?;
                }
            }
        }
        Ok(effect)
    }
}

#[cfg(test)]
#[path = "file_tool_command_tests.rs"]
mod tests;
