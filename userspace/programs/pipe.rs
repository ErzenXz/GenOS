#![no_std]
#![no_main]
mod pipe_io;
use genos_user_runtime as runtime;
use pipe_io::{Error, Io};

#[used]
#[link_section = ".data.process"]
static mut PROCESS: runtime::UserProcessHeader = runtime::UserProcessHeader::empty();

struct Streams {
    reader: u64,
    writer: u64,
}
#[inline(never)]
fn error(error: runtime::StreamError) -> Error {
    match error {
        runtime::StreamError::WouldBlock => Error::WouldBlock,
        runtime::StreamError::Canceled => Error::Canceled,
        runtime::StreamError::BrokenPeer => Error::BrokenPeer,
        _ => Error::Failed,
    }
}
impl Io for Streams {
    #[inline(never)]
    fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        runtime::stream_read(self.reader, output).map_err(error)
    }
    #[inline(never)]
    fn write(&mut self, input: &[u8]) -> Result<usize, Error> {
        runtime::stream_write(self.writer, input).map_err(error)
    }
    #[inline(never)]
    fn wait(&mut self, writing: bool) -> Result<(), Error> {
        let handle = if writing { self.writer } else { self.reader };
        match runtime::stream_wait(handle, 10_000).map_err(error)? {
            runtime::StreamReadiness::Ready | runtime::StreamReadiness::Eof => Ok(()),
            runtime::StreamReadiness::BrokenPeer => Err(Error::BrokenPeer),
            _ => Err(Error::Failed),
        }
    }
    fn pause(&mut self, ticks: u64) -> Result<(), Error> {
        if runtime::sleep(ticks) == 0 {
            Ok(())
        } else {
            Err(Error::Failed)
        }
    }
    fn fault(&mut self) -> Result<(), Error> {
        // SAFETY: this deliberately faults only the calling Ring 3 worker;
        // the process manager owns fault containment and stream reclamation.
        unsafe {
            core::arch::asm!("ud2", options(noreturn));
        }
    }
}

/// # Safety
/// Atomic pipeline spawn supplies a private readable argument until exit and
/// grants the reader/writer before publishing this child as runnable.
#[no_mangle]
#[link_section = ".text._start"]
pub unsafe extern "C" fn _start(
    _token: u64,
    argument: *const u8,
    length: usize,
    reader: u64,
    writer: u64,
) -> ! {
    if argument.is_null() || length == 0 || length > 64 {
        runtime::exit(64);
    }
    if runtime::check_compatibility(
        runtime::ABI_VERSION,
        runtime::IMAGE_LAYOUT_VERSION,
        runtime::FEATURE_STREAMS | runtime::FEATURE_PIPELINES,
    ) != 0
    {
        runtime::exit(78);
    }
    // SAFETY: the entry contract establishes this private stack interval;
    // the checked length is bounded and no reference survives process exit.
    let mode = unsafe { core::slice::from_raw_parts(argument, length) };
    runtime::exit(pipe_io::run(mode, &mut Streams { reader, writer }))
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    runtime::exit(101)
}
