//! Shell-independent, read-only inspection of the mounted RAM namespace.
//! This never accesses media or acknowledges durability. In quarantine the
//! files are the last acknowledged view, which can differ from recovered media.

use crate::{
    console_text::{terminal_data_byte, FixedText},
    input::KeyEvent,
    serial_keys::SerialKeys,
    vfs::{NodeKind, RamVfs, MAX_PATH_BYTES},
};

pub const LINE_BYTES: usize = 80;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputEcho {
    None,
    Char(u8),
    Erase,
    Prompt,
}

pub struct RecoveryConsole {
    keys: SerialKeys,
    line: [u8; LINE_BYTES],
    len: usize,
    overflow: bool,
    last_was_cr: bool,
}

impl Default for RecoveryConsole {
    fn default() -> Self {
        Self::new()
    }
}

impl RecoveryConsole {
    pub const fn new() -> Self {
        Self {
            keys: SerialKeys::new(),
            line: [0; LINE_BYTES],
            len: 0,
            overflow: false,
            last_was_cr: false,
        }
    }

    pub fn expire(&mut self, tick: u64, emit: impl FnMut(&str)) -> InputEcho {
        let key = self.keys.expire(tick);
        self.key(key, None, emit)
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

    fn key(
        &mut self,
        key: Option<KeyEvent>,
        vfs: Option<&RamVfs>,
        mut emit: impl FnMut(&str),
    ) -> InputEcho {
        match key {
            Some(KeyEvent::Enter) => {
                emit("");
                if self.overflow {
                    emit("recovery line rejected: limit=80");
                } else if let Some(vfs) = vfs {
                    inspect(
                        vfs,
                        core::str::from_utf8(&self.line[..self.len]).unwrap_or(""),
                        emit,
                    );
                }
                self.clear();
                InputEcho::Prompt
            }
            Some(KeyEvent::Cancel) => {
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
    if command.len() > LINE_BYTES || !command.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        emit("recovery command rejected; type help");
        return;
    }
    let command = command.trim_matches(' ');
    match command {
        "help" => {
            emit("recovery: help status ls cat /PATH export /PATH");
            emit("read-only mounted RAM view; no remount or durability acknowledgement");
        }
        "status" => {
            emit("recovery view=mounted-ram access=readonly");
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
                for chunk in bytes.chunks(32) {
                    let mut line = FixedText::from_str("hex=");
                    for byte in chunk {
                        let digits = b"0123456789abcdef";
                        let pair = [digits[(byte >> 4) as usize], digits[(byte & 15) as usize]];
                        line.push_str(core::str::from_utf8(&pair).unwrap_or(""));
                    }
                    emit(line.as_str());
                }
                emit("RECOVERY_EXPORT_END");
            }
        }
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
