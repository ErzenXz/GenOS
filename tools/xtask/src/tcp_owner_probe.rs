#![no_std]
#![no_main]
use genos_user_runtime as runtime;

#[repr(C)]
struct ProcessData {
    header: runtime::UserProcessHeader,
    buffer: [u8; 128],
    status: runtime::UserSocketStatus,
}
#[used]
#[link_section = ".data.process"]
static mut DATA: ProcessData = ProcessData {
    header: runtime::UserProcessHeader::empty(),
    buffer: [0; 128],
    status: runtime::UserSocketStatus::empty(),
};
#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(_: u64, _: *const u8, _: usize) -> ! {
    runtime::exit(if cross_owner_child() { 0 } else { 239 });
}
fn handle_error(value: u64) -> bool {
    value >= runtime::ERROR_UNSUPPORTED_VERSION
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    runtime::exit(101)
}

// The native child has a private address space, socket table and exact owner
// incarnation. Its entry token is distinct from the shell console capability.
fn cross_owner_child() -> bool {
    let listener = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(listener)
        || runtime::socket_bind(listener, 18082) != 0
        || runtime::socket_listen(listener, 1) != 0
    {
        return false;
    }
    // SAFETY: this single-threaded child exclusively owns these disjoint static
    // fields. No reference escapes; timer returns update only DATA.header.
    let buffer = unsafe { &mut *core::ptr::addr_of_mut!(DATA.buffer) };
    // SAFETY: same private-process ownership; status and buffer are disjoint.
    let status = unsafe { &mut *core::ptr::addr_of_mut!(DATA.status) };
    let mut stream = None;
    let mut received = 0;
    let mut sent = false;
    let mut success = false;
    for _ in 0..800 {
        if stream.is_none() {
            let accepted = runtime::socket_accept(listener);
            if !handle_error(accepted) {
                stream = Some(accepted);
            }
        }
        if let Some(handle) = stream {
            if !sent {
                let Some(remaining) = buffer.get_mut(received..17) else {
                    break;
                };
                let count = runtime::socket_receive(handle, remaining);
                if count > 0 && count <= (17 - received) as u64 {
                    received += count as usize;
                    if received == 17 {
                        if &buffer[..17] != b"GENOS_OWNER_CHILD"
                            || runtime::socket_send(handle, &buffer[..17]) != 17
                        {
                            break;
                        }
                        sent = true;
                    }
                } else if count != runtime::ERROR_WOULD_BLOCK {
                    break;
                }
            } else if runtime::socket_status(handle, status)
                == core::mem::size_of::<runtime::UserSocketStatus>() as u64
                && status.queued_send == 0
            {
                success = true;
                break;
            }
        }
        if runtime::sleep(1) != 0 {
            break;
        }
    }
    if let Some(handle) = stream {
        success &= runtime::socket_close(handle) == 0;
        success &= runtime::socket_status(handle, status) == runtime::ERROR_INVALID_ARGUMENT;
    }
    success &= runtime::socket_close(listener) == 0;
    success
}
