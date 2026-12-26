//! Shell-independent inspection and bounded snapshot transfer. Device authority
//! stays with the caller; a local serial operator must explicitly authorize each
//! restore/repair attempt. Cancellation or malformed input revokes the grant.

use crate::{
    console_text::{terminal_data_byte, FixedText},
    input::KeyEvent,
    serial_keys::SerialKeys,
    vfs::{NodeKind, RamVfs, MAX_PATH_BYTES},
};

pub const LINE_BYTES: usize = 80;
// Full GFS2 v3 slot, including metadata, checksum and zero padding.
pub const SNAPSHOT_BYTES: usize = crate::storage_format::SLOT_BYTES;
pub const MAX_TRANSFER: usize = SNAPSHOT_BYTES + crate::vfs::LARGE_USER_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryRequest {
    Backup,
    Restore,
    Repair,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Authorization {
    // Keep the static console zero-initialized in BSS.
    Unarmed,
    Restore,
    Repair,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputEcho {
    None,
    Char(u8),
    Erase,
    Prompt,
    MountReadOnly,
    Recovery(RecoveryRequest),
}

pub struct RecoveryConsole<const N: usize = SNAPSHOT_BYTES> {
    keys: SerialKeys,
    line: [u8; LINE_BYTES],
    len: usize,
    overflow: bool,
    last_was_cr: bool,
    media_view: bool,
    snapshot: [u8; N],
    extra: usize,
    received: usize,
    uploading: bool,
    authorization: Authorization,
}

impl Default for RecoveryConsole {
    fn default() -> Self {
        Self::new()
    }
}

impl RecoveryConsole {
    pub const fn new() -> Self {
        Self::with_capacity()
    }
}

impl<const N: usize> RecoveryConsole<N> {
    pub const fn with_capacity() -> Self {
        assert!(N >= SNAPSHOT_BYTES && N <= MAX_TRANSFER);
        Self {
            keys: SerialKeys::new(),
            line: [0; LINE_BYTES],
            len: 0,
            overflow: false,
            last_was_cr: false,
            media_view: false,
            snapshot: [0; N],
            extra: 0,
            received: 0,
            uploading: false,
            authorization: Authorization::Unarmed,
        }
    }

    pub fn expire(&mut self, tick: u64, emit: impl FnMut(&str)) -> InputEcho {
        let key = self.keys.expire(tick);
        self.key(key, None, emit)
    }

    /// Only call after the storage owner has atomically installed a validated
    /// media snapshot. A failed remount preserves the previously labelled view.
    pub fn mounted_read_only(&mut self) {
        self.media_view = true;
    }

    pub fn feed(&mut self, byte: u8, tick: u64, vfs: &RamVfs, emit: impl FnMut(&str)) -> InputEcho {
        if byte == b'\n' && self.last_was_cr {
            self.last_was_cr = false;
            return InputEcho::None;
        }
        self.last_was_cr = byte == b'\r';
        let key = self.keys.feed(byte, tick);
        self.key(key, Some(vfs), emit)
    }

    pub fn snapshot(&self) -> &[u8] {
        &self.snapshot[..SNAPSHOT_BYTES + self.extra]
    }

    pub fn snapshot_mut(&mut self) -> &mut [u8] {
        &mut self.snapshot
    }

    /// Erase complete uploads as well as incomplete/cancelled transfers.
    pub fn finish_transfer(&mut self) {
        self.snapshot.fill(0);
        self.received = 0;
        self.extra = 0;
        self.uploading = false;
        self.authorization = Authorization::Unarmed;
    }

    pub fn prepare_backup(&mut self, encode: impl FnOnce(&mut [u8]) -> Option<usize>) -> bool {
        self.finish_transfer();
        if let Some(length) =
            encode(self.snapshot_mut()).filter(|length| (SNAPSHOT_BYTES..=N).contains(length))
        {
            self.extra = length - SNAPSHOT_BYTES;
            true
        } else {
            self.finish_transfer();
            false
        }
    }

    pub fn emit_backup(&self, mut emit: impl FnMut(&str)) {
        let mut header = FixedText::from_str("RECOVERY_BACKUP_BEGIN bytes=");
        header.push_u64(self.snapshot().len() as u64);
        emit(header.as_str());
        emit_hex(self.snapshot(), &mut emit);
        emit("RECOVERY_BACKUP_END");
    }

    fn transfer_command(&mut self, command: &str, mut emit: impl FnMut(&str)) -> Option<InputEcho> {
        if self.uploading {
            if command == "restore commit" && self.received == self.snapshot().len() {
                self.uploading = false;
                self.authorization = Authorization::Unarmed; // consume before device I/O, even if it fails
                return Some(InputEcho::Recovery(RecoveryRequest::Restore));
            }
            if let Some(data) = command.strip_prefix("data ") {
                if let Some((offset, hex)) = data.split_once(' ') {
                    let offset = offset.parse::<usize>().ok();
                    let count = hex.len() / 2;
                    if offset == Some(self.received)
                        && !hex.is_empty()
                        && hex.len() <= 64
                        && hex.len() % 2 == 0
                        && self.received + count <= self.snapshot().len()
                        && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        for pair in hex.as_bytes().chunks_exact(2) {
                            let digit = |b: u8| {
                                if b.is_ascii_digit() {
                                    b - b'0'
                                } else {
                                    b.to_ascii_lowercase() - b'a' + 10
                                }
                            };
                            self.snapshot[self.received] = digit(pair[0]) * 16 + digit(pair[1]);
                            self.received += 1;
                        }
                        let mut reply = FixedText::from_str("recovery upload bytes=");
                        reply.push_u64(self.received as u64);
                        emit(reply.as_str());
                        return Some(InputEcho::Prompt);
                    }
                }
            }
            self.finish_transfer();
            emit("recovery upload aborted; prior view retained");
            return Some(InputEcho::Prompt);
        }
        let grant = core::mem::replace(&mut self.authorization, Authorization::Unarmed);
        match command {
            "authorize restore" | "authorize repair" => {
                self.finish_transfer();
                self.authorization = if command == "authorize restore" {
                    Authorization::Restore
                } else {
                    Authorization::Repair
                };
                emit(if command == "authorize restore" {
                    "recovery authorization=restore once"
                } else {
                    "recovery authorization=repair once"
                });
                Some(InputEcho::Prompt)
            }
            _ if grant == Authorization::Restore
                && (command == "restore begin" || command.starts_with("restore begin ")) =>
            {
                self.finish_transfer();
                let size = if command == "restore begin" {
                    SNAPSHOT_BYTES
                } else {
                    let number = &command["restore begin ".len()..];
                    let size = number.parse::<usize>().ok()?;
                    if !number.bytes().all(|b| b.is_ascii_digit())
                        || size <= SNAPSHOT_BYTES
                        || size > N
                    {
                        return None;
                    }
                    size
                };
                self.extra = size - SNAPSHOT_BYTES;
                self.uploading = true;
                let mut ready = FixedText::from_str("recovery upload ready bytes=");
                ready.push_u64(size as u64);
                emit(ready.as_str());
                Some(InputEcho::Prompt)
            }
            "repair" if grant == Authorization::Repair => {
                Some(InputEcho::Recovery(RecoveryRequest::Repair))
            }
            "backup" => Some(InputEcho::Recovery(RecoveryRequest::Backup)),
            _ => None,
        }
    }

    fn key(
        &mut self,
        key: Option<KeyEvent>,
        vfs: Option<&RamVfs>,
        mut emit: impl FnMut(&str),
    ) -> InputEcho {
        match key {
            Some(KeyEvent::Enter) => {
                emit("");
                // Copy the bounded command so admission can clear transfer state.
                let line = self.line;
                let command = core::str::from_utf8(&line[..self.len])
                    .unwrap_or("")
                    .trim_matches(' ');
                if !self.overflow {
                    if let Some(result) = self.transfer_command(command, &mut emit) {
                        self.clear();
                        return result;
                    }
                }
                if !self.overflow && command.trim_matches(' ') == "mount readonly" {
                    self.clear();
                    return InputEcho::MountReadOnly;
                }
                if self.overflow {
                    self.finish_transfer();
                    emit("recovery line rejected: limit=80");
                } else if let Some(vfs) = vfs {
                    inspect_view(vfs, command, self.media_view, emit);
                }
                self.clear();
                InputEcho::Prompt
            }
            Some(KeyEvent::Cancel) => {
                self.finish_transfer();
                self.clear();
                emit("^C");
                InputEcho::Prompt
            }
            Some(KeyEvent::Char(byte)) if !self.overflow => {
                if self.len == LINE_BYTES {
                    // Never execute a valid truncated prefix, even after backspace.
                    self.overflow = true;
                    InputEcho::None
                } else {
                    self.line[self.len] = byte;
                    self.len += 1;
                    InputEcho::Char(byte)
                }
            }
            Some(KeyEvent::Backspace) if !self.overflow && self.len > 0 => {
                self.len -= 1;
                self.line[self.len] = 0;
                InputEcho::Erase
            }
            _ => InputEcho::None,
        }
    }

    fn clear(&mut self) {
        self.line.fill(0);
        self.len = 0;
        self.overflow = false;
    }
}

/// All authority is an immutable VFS borrow. No handles, allocation, service
/// dispatch, normal-shell parser, configuration, or device commands are used.
pub fn inspect(vfs: &RamVfs, command: &str, mut emit: impl FnMut(&str)) {
    inspect_view(vfs, command, false, &mut emit);
}

fn inspect_view(vfs: &RamVfs, command: &str, media_view: bool, mut emit: impl FnMut(&str)) {
    if command.len() > LINE_BYTES || !command.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        emit("recovery command rejected; type help");
        return;
    }
    let command = command.trim_matches(' ');
    match command {
        "help" => {
            emit("recovery: help status ls cat /PATH export /PATH");
            emit("mount readonly: recover media snapshot; no writes or durability acknowledgement");
            emit("backup; authorize restore, restore begin, data OFFSET HEX, restore commit");
            emit("authorize repair, repair: one local-console write attempt; Ctrl-C cancels");
        }
        "status" => {
            emit(if media_view {
                "recovery view=media-snapshot access=readonly"
            } else {
                "recovery view=mounted-ram access=readonly"
            });
            match vfs.read("/STORAGE.STATUS") {
                Ok(bytes) => text_lines(bytes, &mut emit),
                Err(_) => emit("storage status unavailable"),
            }
        }
        "ls" => {
            for node in vfs.list_root() {
                let mut line = FixedText::from_str(node.path());
                line.push_str(match node.kind() {
                    NodeKind::File => " file bytes=",
                    NodeKind::Directory => " dir bytes=",
                });
                line.push_u64(node.len() as u64);
                emit(line.as_str());
            }
            emit("recovery listing complete");
        }
        _ => {
            let Some((verb, path)) = command.split_once(' ') else {
                emit("recovery command rejected; type help");
                return;
            };
            if !matches!(verb, "cat" | "export")
                || !path.starts_with('/')
                || path.len() > MAX_PATH_BYTES
                || !path.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
            {
                emit("recovery command rejected; type help");
                return;
            }
            let Ok(bytes) = vfs.read(path) else {
                emit("recovery file unavailable");
                return;
            };
            if verb == "cat" {
                text_lines(bytes, &mut emit);
                emit("recovery read complete");
            } else {
                let mut header = FixedText::from_str("RECOVERY_EXPORT_BEGIN bytes=");
                header.push_u64(bytes.len() as u64);
                emit(header.as_str());
                emit_hex(bytes, &mut emit);
                emit("RECOVERY_EXPORT_END");
            }
        }
    }
}

fn emit_hex(bytes: &[u8], emit: &mut impl FnMut(&str)) {
    for chunk in bytes.chunks(32) {
        let mut line = FixedText::from_str("hex=");
        for byte in chunk {
            let digits = b"0123456789abcdef";
            let pair = [digits[(byte >> 4) as usize], digits[(byte & 15) as usize]];
            line.push_str(core::str::from_utf8(&pair).unwrap_or(""));
        }
        emit(line.as_str());
    }
}

fn text_lines(bytes: &[u8], emit: &mut impl FnMut(&str)) {
    let mut line = FixedText::empty();
    for &byte in bytes {
        if byte == b'\n' || line.len() == LINE_BYTES {
            emit(line.as_str());
            line = FixedText::empty();
            if byte == b'\n' {
                continue;
            }
        }
        let displayed = [terminal_data_byte(byte)];
        line.push_str(core::str::from_utf8(&displayed).unwrap_or("?"));
    }
    if !line.is_empty() {
        emit(line.as_str());
    }
}

#[cfg(test)]
#[path = "recovery_console_tests.rs"]
mod tests;
