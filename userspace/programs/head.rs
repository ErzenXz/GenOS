#![no_std]
#![no_main]
mod common;

/// # Safety
/// Native spawn supplies a readable argument buffer on the private stack,
/// valid until this process exits.
#[no_mangle]
#[link_section = ".text._start"]
pub unsafe extern "C" fn _start(token: u64, argument: *const u8, length: usize) -> ! {
    // SAFETY: native spawn supplies the bounded argument on our private stack
    // and keeps it mapped until exit. start validates length before reading.
    unsafe { common::start(token, argument, length, common::Mode::Head) }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    genos_user_runtime::exit(101)
}
