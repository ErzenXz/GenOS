//! Bounded file utilities shared as source by three independent SDK workspaces.
// Each exported binary selects one variant at compile time.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum Mode {
    Head,
    Wc,
    Hex,
}

pub trait Io {
    fn open(&mut self, path: &[u8]) -> Option<u64>;
    fn read(&mut self, handle: u64, output: &mut [u8]) -> Option<usize>;
    fn write(&mut self, bytes: &[u8]) -> bool;
    fn close(&mut self, handle: u64) -> bool;
}

fn push(output: &mut [u8; 80], position: &mut usize, byte: u8) {
    if let Some(slot) = output.get_mut(*position) {
        *slot = byte;
        *position += 1;
    }
}

fn decimal(mut value: usize, output: &mut [u8; 80], position: &mut usize) {
    let mut digits = [0; 20];
    let mut count = 0;
    for digit in &mut digits {
        *digit = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for digit in digits.iter().take(count).rev() {
        push(output, position, *digit);
    }
}

#[inline(always)]
pub fn run(mode: Mode, path: &[u8], io: &mut impl Io) -> u8 {
    if path.is_empty() || path.len() > 64 || path.contains(&0) {
        return 64;
    }
    let Some(handle) = io.open(path) else {
        return 2;
    };
    let result = process(mode, handle, io);
    if !io.close(handle) {
        return 2;
    }
    result
}

#[inline(always)]
fn process(mode: Mode, handle: u64, io: &mut impl Io) -> u8 {
    let mut input = [0; 80];
    let mut lines = 0;
    let mut words = 0;
    let mut bytes = 0usize;
    let mut in_word = false;
    let mut head_output = [0; 80];
    let mut head_length = 0;
    let mut head_has_content = false;
    'reading: loop {
        let Some(count) = io.read(handle, &mut input) else {
            return 2;
        };
        if count > input.len() {
            return 2;
        }
        if count == 0 {
            break;
        }
        match mode {
            Mode::Head => {
                for byte in input.get(..count).unwrap_or(&[]) {
                    if *byte == b'\n' {
                        // A line already emitted as an exact 80-byte record
                        // needs no extra empty record at its terminating LF.
                        let line = if !head_has_content {
                            b" ".as_slice()
                        } else {
                            head_output.get(..head_length).unwrap_or(&[])
                        };
                        if !line.is_empty() && !io.write(line) {
                            return 2;
                        }
                        head_length = 0;
                        head_has_content = false;
                        lines += 1;
                        if lines == 10 {
                            break 'reading;
                        }
                    } else {
                        push(&mut head_output, &mut head_length, *byte);
                        head_has_content = true;
                        if head_length == head_output.len() {
                            if !io.write(&head_output) {
                                return 2;
                            }
                            head_length = 0;
                        }
                    }
                }
            }
            Mode::Wc => {
                for byte in input.get(..count).unwrap_or(&[]) {
                    lines += usize::from(*byte == b'\n');
                    let whitespace = byte.is_ascii_whitespace();
                    words += usize::from(!whitespace && !in_word);
                    in_word = !whitespace;
                }
                bytes += count;
            }
            Mode::Hex => {
                for row in input.get(..count).unwrap_or(&[]).chunks(16) {
                    let mut output = [b' '; 80];
                    const DIGITS: &[u8; 16] = b"0123456789abcdef";
                    for (index, digit) in output[..8].iter_mut().enumerate() {
                        *digit = DIGITS[(bytes >> ((7 - index) * 4)) & 15];
                    }
                    output[8] = b':';
                    let mut position = 9;
                    for byte in row {
                        push(&mut output, &mut position, b' ');
                        push(&mut output, &mut position, DIGITS[(byte >> 4) as usize]);
                        push(&mut output, &mut position, DIGITS[(byte & 15) as usize]);
                    }
                    if !io.write(output.get(..position).unwrap_or(&[])) {
                        return 2;
                    }
                    bytes += row.len();
                }
            }
        }
    }
    if matches!(mode, Mode::Head)
        && head_length != 0
        && !io.write(head_output.get(..head_length).unwrap_or(&[]))
    {
        return 2;
    }
    if matches!(mode, Mode::Wc) {
        let mut output = [0; 80];
        let mut position = 0;
        for (label, value) in [
            (b"lines=".as_slice(), lines),
            (b" words=".as_slice(), words),
            (b" bytes=".as_slice(), bytes),
        ] {
            for byte in label {
                push(&mut output, &mut position, *byte);
            }
            decimal(value, &mut output, &mut position);
        }
        if !io.write(output.get(..position).unwrap_or(&[])) {
            return 2;
        }
    }
    0
}

#[cfg(target_os = "none")]
mod native {
    use super::*;
    use genos_user_runtime as runtime;

    #[used]
    #[link_section = ".data.process"]
    static mut PROCESS: runtime::UserProcessHeader = runtime::UserProcessHeader::empty();
    // Kernel file copyout accepts the mapped data page, not the user stack.
    static mut INPUT: [u8; 80] = [0; 80];

    struct NativeIo;
    impl Io for NativeIo {
        fn open(&mut self, path: &[u8]) -> Option<u64> {
            let handle = runtime::open_file(path);
            (handle < runtime::ERROR_UNAVAILABLE).then_some(handle)
        }
        fn read(&mut self, handle: u64, output: &mut [u8]) -> Option<usize> {
            // SAFETY: INPUT is this single-threaded process's private writable
            // page. The synchronous syscall completes before the copy; no other
            // references to this static exist or survive this method.
            let buffer = unsafe {
                core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(INPUT).cast::<u8>(), 80)
            };
            let count = runtime::read_handle(handle, buffer);
            if count > output.len() as u64 || count > buffer.len() as u64 {
                return None;
            }
            // SAFETY: count was bounded by output length, and the kernel read
            // cannot exceed the 80-byte static buffer supplied above.
            unsafe {
                core::ptr::copy_nonoverlapping(buffer.as_ptr(), output.as_mut_ptr(), count as usize)
            };
            Some(count as usize)
        }
        fn write(&mut self, bytes: &[u8]) -> bool {
            if runtime::write(bytes) != bytes.len() as u64 {
                return false;
            }
            // Output is a single pending record. Yield before another write
            // so the manager can consume this chunk rather than overwrite it.
            runtime::yield_now();
            true
        }
        fn close(&mut self, handle: u64) -> bool {
            runtime::close_handle(handle) == 0
        }
    }

    /// # Safety
    /// Native spawn supplies a readable argument of `length` bytes on the
    /// process's private stack, valid until exit; no application aliases it.
    #[inline(always)]
    pub unsafe fn start(argument: *const u8, length: usize, mode: Mode) -> ! {
        if runtime::check_compatibility(runtime::ABI_VERSION, runtime::IMAGE_LAYOUT_VERSION, 0) != 0
        {
            runtime::exit(78);
        }
        if argument.is_null() || length == 0 || length > 64 {
            runtime::exit(64);
        }
        let mut path = [0; 64];
        // SAFETY: the spawn contract above establishes validity; length was
        // bounded before reading, and the local copy owns all later accesses.
        unsafe { core::ptr::copy_nonoverlapping(argument, path.as_mut_ptr(), length) };
        runtime::exit(run(mode, path.get(..length).unwrap_or(&[]), &mut NativeIo))
    }
}

#[cfg(target_os = "none")]
pub use native::start;
