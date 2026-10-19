//! Validation-only syscalls against the production file and storage paths.
use genos_user_runtime as runtime;

const PATH: &[u8] = b"/USER/Q";
const OVERFLOW: &[u8] = b"/USER/QX";
const RIGHTS: u64 = runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE;

fn valid(handle: u64) -> bool {
    handle != 0 && handle < runtime::ERROR_TIMED_OUT
}

#[inline(never)]
fn position(handle: u64, offset: u64, stat: &mut runtime::UserFileStat) -> bool {
    stat_handle(handle, stat) == core::mem::size_of_val(stat) as u64 && stat.offset == offset
}

// Keep repeated syscall setup shared so this fixture fits the existing native
// executable budget alongside the other validation probes.
#[inline(never)]
pub(super) fn read_handle(handle: u64, output: &mut [u8]) -> u64 {
    runtime::read_handle(handle, output)
}
#[inline(never)]
pub(super) fn write_handle(handle: u64, input: &[u8]) -> u64 {
    runtime::write_handle(handle, input)
}
#[inline(never)]
pub(super) fn close_handle(handle: u64) -> u64 {
    runtime::close_handle(handle)
}
#[inline(never)]
pub(super) fn open_file(path: &[u8]) -> u64 {
    runtime::open_file(path)
}
#[inline(never)]
pub(super) fn open_file_with_rights(path: &[u8], rights: u64) -> u64 {
    runtime::open_file_with_rights(path, rights)
}
#[inline(never)]
pub(super) fn remove_path(parent: u64, name: &[u8]) -> u64 {
    runtime::remove_path(parent, name)
}

#[inline(never)]
pub(super) fn truncate_handle(handle: u64) -> u64 {
    runtime::truncate_handle(handle)
}
#[inline(never)]
pub(super) fn stat_handle(handle: u64, stat: &mut runtime::UserFileStat) -> u64 {
    runtime::stat_handle(handle, stat)
}

#[inline(never)]
pub fn run(
    console: u64,
    buffer: &mut [u8; runtime::FILE_READ_MAX],
    stat: &mut runtime::UserFileStat,
) -> bool {
    // This probe owns only newly created fixture paths, including on reruns.
    if open_file(PATH) != runtime::ERROR_UNAVAILABLE
        || open_file(OVERFLOW) != runtime::ERROR_UNAVAILABLE
    {
        return false;
    }
    let parent = open_file_with_rights(
        b"/USER",
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_MANAGE,
    );
    let writer = open_file_with_rights(PATH, RIGHTS);
    if !valid(parent) || !valid(writer) || truncate_handle(writer) != 0 {
        return false;
    }
    // Open before extension: its cached size is zero, but reads see live bytes.
    let reader = open_file(PATH);
    let spare = open_file_with_rights(PATH, runtime::FILE_RIGHT_WRITE);
    if !valid(reader)
        || !valid(spare)
        || read_handle(reader, &mut []) != 0
        || write_handle(writer, &[]) != 0
        || read_handle(spare, &mut []) != runtime::ERROR_INVALID_ARGUMENT
        || write_handle(reader, &[]) != runtime::ERROR_INVALID_ARGUMENT
        || read_handle(parent, &mut []) != runtime::ERROR_INVALID_ARGUMENT
        || write_handle(parent, &[]) != runtime::ERROR_INVALID_ARGUMENT
        || read_handle(console, &mut []) != runtime::ERROR_INVALID_ARGUMENT
        || write_handle(console, &[]) != runtime::ERROR_INVALID_ARGUMENT
        || open_file_with_rights(OVERFLOW, RIGHTS) != runtime::ERROR_UNAVAILABLE
        || close_handle(spare) != 0
        || read_handle(spare, &mut []) != runtime::ERROR_INVALID_ARGUMENT
        || write_handle(spare, &[]) != runtime::ERROR_INVALID_ARGUMENT
        || open_file(OVERFLOW) != runtime::ERROR_UNAVAILABLE
    {
        return false;
    }
    // A rejected fifth open must not create a file. Closing one handle must
    // release that budget so an explicit retry can create and remove it.
    let retry = open_file_with_rights(OVERFLOW, RIGHTS);
    if !valid(retry)
        || retry == spare
        || close_handle(retry) != 0
        || remove_path(parent, b"QX") != 0
    {
        return false;
    }

    if !transfer(writer, reader, buffer, stat) {
        return false;
    }
    // Reopen has an independent cursor and sees the reclaimed file capacity.
    let fresh = open_file(PATH);
    if !valid(fresh)
        || read_handle(fresh, buffer) != 1
        || &buffer[..1] != b"r"
        || read_handle(fresh, buffer) != 0
        || close_handle(fresh) != 0
        || close_handle(reader) != 0
        || read_handle(reader, buffer) != runtime::ERROR_INVALID_ARGUMENT
        || read_handle(reader, &mut []) != runtime::ERROR_INVALID_ARGUMENT
        || close_handle(writer) != 0
        || write_handle(writer, &[]) != runtime::ERROR_INVALID_ARGUMENT
        || remove_path(parent, b"Q") != 0
    {
        return false;
    }
    let clean =
        close_handle(writer) == runtime::ERROR_INVALID_ARGUMENT && close_handle(parent) == 0;
    let message = b"file quota ready";
    clean
        && runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            == message.len() as u64
}

#[inline(never)]
fn transfer(
    writer: u64,
    reader: u64,
    buffer: &mut [u8; runtime::FILE_READ_MAX],
    stat: &mut runtime::UserFileStat,
) -> bool {
    for chunk in 0..4 {
        buffer.fill(b'0' + chunk);
        let count = if chunk == 3 { 126 } else { 128 };
        if write_handle(writer, &buffer[..count]) != count as u64 {
            return false;
        }
    }
    if write_handle(writer, b"xyz") != 2
        || !position(writer, 512, stat)
        || stat.size != 512
        || write_handle(writer, &[]) != 0
        || !position(writer, 512, stat)
        || write_handle(writer, b"z") != runtime::ERROR_UNAVAILABLE
        || !position(writer, 512, stat)
        || stat.size != 512
        || write_handle(reader, b"z") != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }
    for chunk in 0..4 {
        let count = if chunk == 3 { 126 } else { 128 };
        if read_handle(reader, buffer) != 128
            || buffer[..count].iter().any(|byte| *byte != b'0' + chunk)
            || (chunk == 3 && &buffer[126..] != b"xy")
            || !position(reader, (u64::from(chunk) + 1) * 128, stat)
        {
            return false;
        }
    }
    if read_handle(reader, buffer) != 0
        || read_handle(reader, &mut []) != 0
        || read_handle(reader, buffer) != 0
        || !position(reader, 512, stat)
        || truncate_handle(writer) != 0
        || write_handle(writer, &[]) != 0
        || read_handle(reader, &mut []) != 0
        || read_handle(reader, buffer) != 0
        || !position(reader, 512, stat)
        || !position(writer, 0, stat)
        || write_handle(writer, b"r") != 1
        || read_handle(reader, buffer) != 0
        || !position(reader, 512, stat)
    {
        return false;
    }
    true
}
