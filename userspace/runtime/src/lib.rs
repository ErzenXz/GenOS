#![no_std]

#[cfg(target_arch = "x86_64")]
use core::arch::asm;

pub use genos_abi::{
    UserChannelMessage, UserDirectoryEntry, UserFileStat, UserInputEvent, UserNetworkConfig,
    UserProcessHeader, UserProcessStatus, UserSocketStatus, UserSystemInfo,
    USER_ABI_VERSION as ABI_VERSION, USER_CHANNEL_MESSAGE_SIZE as CHANNEL_MESSAGE_SIZE,
    USER_CONSOLE_LINE_ERROR as CONSOLE_LINE_ERROR, USER_CONSOLE_LINE_OUTPUT as CONSOLE_LINE_OUTPUT,
    USER_CONSOLE_LINE_PROMPT as CONSOLE_LINE_PROMPT,
    USER_CONSOLE_LINE_STATUS as CONSOLE_LINE_STATUS, USER_CONSOLE_TEXT_MAX as CONSOLE_TEXT_MAX,
    USER_DIRECTORY_NAME_MAX as DIRECTORY_NAME_MAX,
    USER_ENDPOINT_HANDLE_CAPACITY as ENDPOINT_HANDLE_CAPACITY,
    USER_ENDPOINT_QUEUE_CAPACITY as ENDPOINT_QUEUE_CAPACITY, USER_ERROR_CANCELED as ERROR_CANCELED,
    USER_ERROR_INVALID_ARGUMENT as ERROR_INVALID_ARGUMENT, USER_ERROR_TIMED_OUT as ERROR_TIMED_OUT,
    USER_ERROR_UNAVAILABLE as ERROR_UNAVAILABLE, USER_ERROR_WOULD_BLOCK as ERROR_WOULD_BLOCK,
    USER_EXECUTABLE_PAGE_CAPACITY as EXECUTABLE_PAGE_CAPACITY,
    USER_FILE_HANDLE_CAPACITY as FILE_HANDLE_CAPACITY,
    USER_FILE_KIND_DIRECTORY as FILE_KIND_DIRECTORY, USER_FILE_KIND_REGULAR as FILE_KIND_REGULAR,
    USER_FILE_READ_MAX as FILE_READ_MAX, USER_FILE_RIGHT_MANAGE as FILE_RIGHT_MANAGE,
    USER_FILE_RIGHT_READ as FILE_RIGHT_READ, USER_FILE_RIGHT_WRITE as FILE_RIGHT_WRITE,
    USER_FILE_WRITE_MAX as FILE_WRITE_MAX, USER_ICMP_ECHO_PORT as ICMP_ECHO_PORT,
    USER_IMAGE_LAYOUT_VERSION as IMAGE_LAYOUT_VERSION, USER_INPUT_KIND_KEY as INPUT_KIND_KEY,
    USER_INPUT_KIND_POINTER_BUTTON as INPUT_KIND_POINTER_BUTTON,
    USER_INPUT_KIND_POINTER_MOVE as INPUT_KIND_POINTER_MOVE, USER_INPUT_MASK_ALL as INPUT_MASK_ALL,
    USER_INPUT_MASK_KEYBOARD as INPUT_MASK_KEYBOARD, USER_INPUT_MASK_POINTER as INPUT_MASK_POINTER,
    USER_KEY_ARROW_DOWN as KEY_ARROW_DOWN, USER_KEY_ARROW_LEFT as KEY_ARROW_LEFT,
    USER_KEY_ARROW_RIGHT as KEY_ARROW_RIGHT, USER_KEY_ARROW_UP as KEY_ARROW_UP,
    USER_KEY_BACKSPACE as KEY_BACKSPACE, USER_KEY_CANCEL as KEY_CANCEL, USER_KEY_CHAR as KEY_CHAR,
    USER_KEY_DELETE as KEY_DELETE, USER_KEY_END as KEY_END, USER_KEY_ENTER as KEY_ENTER,
    USER_KEY_ESCAPE as KEY_ESCAPE, USER_KEY_HOME as KEY_HOME, USER_KEY_TAB as KEY_TAB,
    USER_MESSAGE_CAPACITY as MESSAGE_CAPACITY, USER_PAGE_SIZE as PAGE_SIZE,
    USER_PATH_MAX as PATH_MAX, USER_PING_REPLY as PING_REPLY,
    USER_POINTER_BUTTON_LEFT as POINTER_BUTTON_LEFT,
    USER_POINTER_BUTTON_MIDDLE as POINTER_BUTTON_MIDDLE,
    USER_POINTER_BUTTON_RIGHT as POINTER_BUTTON_RIGHT,
    USER_PROCESS_HANDLE_CAPACITY as PROCESS_HANDLE_CAPACITY,
    USER_PROCESS_IMAGE_INIT as PROCESS_IMAGE_INIT, USER_PROCESS_MODE_HOLD as PROCESS_MODE_HOLD,
    USER_PROCESS_MODE_NORMAL as PROCESS_MODE_NORMAL, USER_PROCESS_STATE_EXITED as PROCESS_EXITED,
    USER_PROCESS_STATE_FAULTED as PROCESS_FAULTED, USER_PROCESS_STATE_KILLED as PROCESS_KILLED,
    USER_PROCESS_STATE_PAUSED as PROCESS_PAUSED, USER_PROCESS_STATE_READY as PROCESS_READY,
    USER_PROCESS_STATE_SLEEPING as PROCESS_SLEEPING, USER_PROCESS_STATE_WAITING as PROCESS_WAITING,
    USER_SOCKET_BUFFER_CAPACITY as SOCKET_BUFFER_CAPACITY,
    USER_SOCKET_HANDLE_CAPACITY as SOCKET_HANDLE_CAPACITY,
    USER_SOCKET_LISTENER_BACKLOG_CAPACITY as SOCKET_LISTENER_BACKLOG_CAPACITY,
    USER_SOCKET_LISTENER_PORT_MIN as SOCKET_LISTENER_PORT_MIN,
    USER_SOCKET_PROTOCOL_ICMP_ECHO as SOCKET_PROTOCOL_ICMP_ECHO,
    USER_SOCKET_PROTOCOL_TCP_STREAM as SOCKET_PROTOCOL_TCP_STREAM,
    USER_SOCKET_PROTOCOL_UDP as SOCKET_PROTOCOL_UDP,
    USER_SOCKET_READY_ACCEPT as SOCKET_READY_ACCEPT,
    USER_SOCKET_READY_CLOSED as SOCKET_READY_CLOSED,
    USER_SOCKET_READY_CONNECTED as SOCKET_READY_CONNECTED,
    USER_SOCKET_READY_ERROR as SOCKET_READY_ERROR, USER_SOCKET_READY_MASK as SOCKET_READY_MASK,
    USER_SOCKET_READY_READABLE as SOCKET_READY_READABLE,
    USER_SOCKET_READY_WRITABLE as SOCKET_READY_WRITABLE,
    USER_SOCKET_SHUTDOWN_BOTH as SOCKET_SHUTDOWN_BOTH,
    USER_SOCKET_SHUTDOWN_READ as SOCKET_SHUTDOWN_READ,
    USER_SOCKET_SHUTDOWN_WRITE as SOCKET_SHUTDOWN_WRITE,
    USER_SOCKET_STATE_BOUND as SOCKET_STATE_BOUND, USER_SOCKET_STATE_CLOSED as SOCKET_STATE_CLOSED,
    USER_SOCKET_STATE_CONNECTING as SOCKET_STATE_CONNECTING,
    USER_SOCKET_STATE_ESTABLISHED as SOCKET_STATE_ESTABLISHED,
    USER_SOCKET_STATE_FAILED as SOCKET_STATE_FAILED,
    USER_SOCKET_STATE_LISTENING as SOCKET_STATE_LISTENING,
    USER_SOCKET_STATE_OPEN as SOCKET_STATE_OPEN,
    USER_SOCKET_STATE_READ_CLOSED as SOCKET_STATE_READ_CLOSED,
    USER_SOCKET_STATE_WRITE_CLOSED as SOCKET_STATE_WRITE_CLOSED,
    USER_SOCKET_WAIT_MAX_TICKS as SOCKET_WAIT_MAX_TICKS, USER_TIMER_HZ as TIMER_HZ,
};
pub const STACK_GUARD: u64 = 0x0000_4000_0000_b000;
pub use genos_abi::{
    USER_CONSOLE_INTERRUPT_ARM as CONSOLE_INTERRUPT_ARM,
    USER_CONSOLE_INTERRUPT_DISARM as CONSOLE_INTERRUPT_DISARM,
    USER_CONSOLE_INTERRUPT_TAKE as CONSOLE_INTERRUPT_TAKE,
    USER_FEATURE_CONSOLE_INTERRUPT as FEATURE_CONSOLE_INTERRUPT,
    USER_FEATURE_PROCESS_PAUSE as FEATURE_PROCESS_PAUSE,
    USER_FEATURE_TIMED_INPUT as FEATURE_TIMED_INPUT, USER_FEATURE_UPTIME as FEATURE_UPTIME,
};

/// Check FEATURE_CONSOLE_INTERRUPT before use. ARM/DISARM return zero; TAKE
/// consumes a coalesced Ctrl-C and returns 0/1. Only the live console owner may
/// control its latch. Duplicate ARM fails without discarding a pending event.
pub fn console_interrupt(console: u64, operation: u64) -> u64 {
    // SAFETY: scalar arguments only; kernel authenticates the console capability.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_CONSOLE_INTERRUPT,
            [console, operation, 0, 0, 0, 0],
        )
    }
}
pub use genos_abi::{
    USER_CONSOLE_MODE_DELEGATE as CONSOLE_MODE_DELEGATE,
    USER_CONSOLE_MODE_ECHO as CONSOLE_MODE_ECHO, USER_CONSOLE_MODE_GET as CONSOLE_MODE_GET,
    USER_CONSOLE_MODE_LITERAL as CONSOLE_MODE_LITERAL, USER_CONSOLE_MODE_SET as CONSOLE_MODE_SET,
    USER_FEATURE_CONSOLE_MODE as FEATURE_CONSOLE_MODE,
    USER_FEATURE_FOREGROUND as FEATURE_FOREGROUND,
};

/// Check FEATURE_CONSOLE_MODE first. GET (mode zero) returns mode bits; SET
/// returns zero. ECHO enables local serial input echo; LITERAL delivers every
/// serial byte as KEY_CHAR without escape decoding or CR/LF folding. With
/// FEATURE_FOREGROUND an armed shell passes DELEGATE and an owned pipeline
/// handle. Enrolled children use their startup token for GET/SET until
/// retirement or disarm. Raw Ctrl-C remains reserved for the shell.
pub fn console_mode(console: u64, operation: u64, mode: u64) -> u64 {
    // SAFETY: scalar-only trap; the manager authenticates the exact live console
    // capability and registry rights before reading or changing bounded mode state.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_CONSOLE_MODE,
            [console, operation, mode, 0, 0, 0],
        )
    }
}

pub use genos_abi::{
    USER_FEATURE_FILE_TOOLS as FEATURE_FILE_TOOLS, USER_FILE_TOOL_APPEND as FILE_TOOL_APPEND,
    USER_FILE_TOOL_COPY as FILE_TOOL_COPY, USER_FILE_TOOL_DELETE as FILE_TOOL_DELETE,
    USER_FILE_TOOL_MOVE as FILE_TOOL_MOVE, USER_FILE_TOOL_REPLACE as FILE_TOOL_REPLACE,
};

/// One bounded file operation and save acknowledgement. Check FEATURE_FILE_TOOLS
/// first. Move replaces files atomically; old source/destination handles revoke.
/// Edit line numbers are one-based; append uses line zero. Empty text is valid.
pub fn file_tool(operation: u64, source: &[u8], argument: &[u8], line: u64) -> u64 {
    // SAFETY: inputs remain borrowed for the synchronous trap; the kernel copies
    // and validates both complete ranges before parking this process.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_FILE_TOOL,
            [
                operation,
                source.as_ptr() as u64,
                source.len() as u64,
                argument.as_ptr() as u64,
                argument.len() as u64,
                line,
            ],
        )
    }
}
pub use genos_abi::{
    USER_ERROR_UNSUPPORTED_VERSION as ERROR_UNSUPPORTED_VERSION,
    USER_FEATURE_OWNED_HEAP as FEATURE_OWNED_HEAP, USER_HEAP_PAGE_CAPACITY as HEAP_PAGE_CAPACITY,
};

use genos_abi::{
    USER_SYSCALL_ABI_VERSION as SYSCALL_ABI_VERSION,
    USER_SYSCALL_CLOSE_ENDPOINT as SYSCALL_CLOSE_ENDPOINT,
    USER_SYSCALL_CLOSE_HANDLE as SYSCALL_CLOSE_HANDLE,
    USER_SYSCALL_CONNECT_ENDPOINT as SYSCALL_CONNECT_ENDPOINT,
    USER_SYSCALL_CONSOLE_CLEAR as SYSCALL_CONSOLE_CLEAR,
    USER_SYSCALL_CONSOLE_SET_INPUT as SYSCALL_CONSOLE_SET_INPUT,
    USER_SYSCALL_CONSOLE_WRITE as SYSCALL_CONSOLE_WRITE,
    USER_SYSCALL_CREATE_DIRECTORY as SYSCALL_CREATE_DIRECTORY,
    USER_SYSCALL_CREATE_ENDPOINT as SYSCALL_CREATE_ENDPOINT, USER_SYSCALL_EXIT as SYSCALL_EXIT,
    USER_SYSCALL_NETWORK_CONFIG as SYSCALL_NETWORK_CONFIG,
    USER_SYSCALL_OPEN_FILE as SYSCALL_OPEN_FILE,
    USER_SYSCALL_OPEN_FILE_WITH_RIGHTS as SYSCALL_OPEN_FILE_WITH_RIGHTS,
    USER_SYSCALL_PING as SYSCALL_PING, USER_SYSCALL_PROCESS_KILL as SYSCALL_PROCESS_KILL,
    USER_SYSCALL_PROCESS_LAUNCH as SYSCALL_PROCESS_LAUNCH,
    USER_SYSCALL_PROCESS_REAP as SYSCALL_PROCESS_REAP,
    USER_SYSCALL_PROCESS_STATUS as SYSCALL_PROCESS_STATUS,
    USER_SYSCALL_READ_DIRECTORY as SYSCALL_READ_DIRECTORY,
    USER_SYSCALL_READ_FILE as SYSCALL_READ_FILE, USER_SYSCALL_READ_HANDLE as SYSCALL_READ_HANDLE,
    USER_SYSCALL_RECEIVE_ENDPOINT as SYSCALL_RECEIVE_ENDPOINT,
    USER_SYSCALL_REMOVE_PATH as SYSCALL_REMOVE_PATH, USER_SYSCALL_REPORT as SYSCALL_REPORT,
    USER_SYSCALL_SEND_ENDPOINT as SYSCALL_SEND_ENDPOINT,
    USER_SYSCALL_SET_WORKING_DIRECTORY as SYSCALL_SET_WORKING_DIRECTORY,
    USER_SYSCALL_SLEEP as SYSCALL_SLEEP, USER_SYSCALL_SOCKET_ACCEPT as SYSCALL_SOCKET_ACCEPT,
    USER_SYSCALL_SOCKET_BIND as SYSCALL_SOCKET_BIND,
    USER_SYSCALL_SOCKET_CLOSE as SYSCALL_SOCKET_CLOSE,
    USER_SYSCALL_SOCKET_CONNECT as SYSCALL_SOCKET_CONNECT,
    USER_SYSCALL_SOCKET_LISTEN as SYSCALL_SOCKET_LISTEN,
    USER_SYSCALL_SOCKET_OPEN as SYSCALL_SOCKET_OPEN,
    USER_SYSCALL_SOCKET_RECEIVE as SYSCALL_SOCKET_RECEIVE,
    USER_SYSCALL_SOCKET_SEND as SYSCALL_SOCKET_SEND,
    USER_SYSCALL_SOCKET_SHUTDOWN as SYSCALL_SOCKET_SHUTDOWN,
    USER_SYSCALL_SOCKET_STATUS as SYSCALL_SOCKET_STATUS,
    USER_SYSCALL_SOCKET_WAIT as SYSCALL_SOCKET_WAIT,
    USER_SYSCALL_STAT_HANDLE as SYSCALL_STAT_HANDLE,
    USER_SYSCALL_SYSTEM_INFO as SYSCALL_SYSTEM_INFO,
    USER_SYSCALL_TCP_EXCHANGE as SYSCALL_TCP_EXCHANGE,
    USER_SYSCALL_TRUNCATE_HANDLE as SYSCALL_TRUNCATE_HANDLE,
    USER_SYSCALL_UDP_EXCHANGE as SYSCALL_UDP_EXCHANGE,
    USER_SYSCALL_WAIT_CHILD as SYSCALL_WAIT_CHILD, USER_SYSCALL_WAIT_INPUT as SYSCALL_WAIT_INPUT,
    USER_SYSCALL_WORKING_DIRECTORY as SYSCALL_WORKING_DIRECTORY,
    USER_SYSCALL_WRITE as SYSCALL_WRITE, USER_SYSCALL_WRITE_HANDLE as SYSCALL_WRITE_HANDLE,
    USER_SYSCALL_YIELD as SYSCALL_YIELD,
};

pub fn ping() -> u64 {
    unsafe { syscall(SYSCALL_PING, [0; 6]) }
}

pub fn abi_version() -> u64 {
    unsafe { syscall(SYSCALL_ABI_VERSION, [0; 6]) }
}

/// Check the exact ABI/layout and all required optional features before use.
pub fn check_compatibility(abi: u64, layout: u64, features: u64) -> u64 {
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_CHECK_COMPATIBILITY,
            [abi, layout, features, 0, 0, 0],
        )
    }
}

/// Map 1..=32 anonymous zeroed RW/NX pages; return their address or an ABI error.
pub fn heap_map(pages: u64) -> u64 {
    unsafe { syscall(genos_abi::USER_SYSCALL_HEAP_MAP, [pages, 0, 0, 0, 0, 0]) }
}

/// Release a page-aligned range owned by this process's heap.
///
/// # Safety
/// The caller must end every reference and access to the range before unmapping
/// it. A later allocation may reuse the same virtual address.
pub unsafe fn heap_unmap(address: u64, pages: u64) -> u64 {
    syscall(
        genos_abi::USER_SYSCALL_HEAP_UNMAP,
        [address, pages, 0, 0, 0, 0],
    )
}

pub fn yield_now() -> u64 {
    unsafe { syscall(SYSCALL_YIELD, [0; 6]) }
}

pub fn report_u64(value: *const u64) -> u64 {
    unsafe { syscall(SYSCALL_REPORT, [value as u64, 8, 0, 0, 0, 0]) }
}

pub fn write(bytes: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_WRITE,
            [bytes.as_ptr() as u64, bytes.len() as u64, 0, 0, 0, 0],
        )
    }
}

/// Whole logical seconds since timer initialization. Old kernels and
/// restricted profiles can refuse the call. No wall clock is implied.
pub fn uptime_seconds() -> Option<u64> {
    // SAFETY: this scalar query has no pointer arguments.
    let value = unsafe { syscall(genos_abi::USER_SYSCALL_UPTIME, [0; 6]) };
    (value <= u64::MAX / TIMER_HZ).then_some(value)
}

/// A public DNS query tag, potentially sequential on a CPU without entropy.
pub fn dns_id() -> Option<u16> {
    // SAFETY: scalar syscall with zero reserved arguments and no pointers.
    u16::try_from(unsafe { syscall(genos_abi::USER_SYSCALL_DNS_ID, [0; 6]) }).ok()
}

pub fn sleep(ticks: u64) -> u64 {
    unsafe { syscall(SYSCALL_SLEEP, [ticks, 0, 0, 0, 0, 0]) }
}

pub fn create_endpoint() -> u64 {
    unsafe { syscall(SYSCALL_CREATE_ENDPOINT, [0; 6]) }
}

pub fn connect_endpoint(pid: u8) -> u64 {
    unsafe { syscall(SYSCALL_CONNECT_ENDPOINT, [pid as u64, 0, 0, 0, 0, 0]) }
}

pub fn send_endpoint(handle: u64, value: u64) -> u64 {
    unsafe { syscall(SYSCALL_SEND_ENDPOINT, [handle, value, 0, 0, 0, 0]) }
}

pub fn receive_endpoint(handle: u64, message: &mut UserChannelMessage) -> u64 {
    unsafe {
        syscall(
            SYSCALL_RECEIVE_ENDPOINT,
            [
                handle,
                message as *mut UserChannelMessage as u64,
                core::mem::size_of::<UserChannelMessage>() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn close_endpoint(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_CLOSE_ENDPOINT, [handle, 0, 0, 0, 0, 0]) }
}

pub fn console_write(handle: u64, bytes: &[u8], kind: u64) -> u64 {
    unsafe {
        syscall(
            SYSCALL_CONSOLE_WRITE,
            [
                handle,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                kind,
                0,
                0,
            ],
        )
    }
}

pub fn console_set_input(handle: u64, bytes: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_CONSOLE_SET_INPUT,
            [
                handle,
                if bytes.is_empty() {
                    0
                } else {
                    bytes.as_ptr() as u64
                },
                bytes.len() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn console_clear(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_CONSOLE_CLEAR, [handle, 0, 0, 0, 0, 0]) }
}

pub fn wait_child(pid: u8) -> u64 {
    unsafe { syscall(SYSCALL_WAIT_CHILD, [pid as u64, 0, 0, 0, 0, 0]) }
}

pub fn system_info(info: &mut UserSystemInfo) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SYSTEM_INFO,
            [
                info as *mut UserSystemInfo as u64,
                core::mem::size_of::<UserSystemInfo>() as u64,
                0,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn network_config(config: &mut UserNetworkConfig) -> u64 {
    unsafe {
        syscall(
            SYSCALL_NETWORK_CONFIG,
            [
                config as *mut UserNetworkConfig as u64,
                core::mem::size_of::<UserNetworkConfig>() as u64,
                0,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn udp_exchange(target: u32, port: u16, request: &[u8], response: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_UDP_EXCHANGE,
            [
                target as u64,
                port as u64,
                request.as_ptr() as u64,
                request.len() as u64,
                response.as_mut_ptr() as u64,
                response.len() as u64,
            ],
        )
    }
}

pub fn tcp_exchange(target: u32, port: u16, request: &[u8], response: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_TCP_EXCHANGE,
            [
                target as u64,
                port as u64,
                request.as_ptr() as u64,
                request.len() as u64,
                response.as_mut_ptr() as u64,
                response.len() as u64,
            ],
        )
    }
}

pub fn socket_open(protocol: u64) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_OPEN, [protocol, 0, 0, 0, 0, 0]) }
}

pub fn socket_connect(handle: u64, target: u32, port: u16) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SOCKET_CONNECT,
            [handle, target as u64, port as u64, 0, 0, 0],
        )
    }
}

pub use genos_abi::USER_SOCKET_PROTOCOL_UDP6 as SOCKET_PROTOCOL_UDP6;

/// Pass the unspecified address with port 53 to snapshot the live RDNSS server.
pub fn socket_connect6(handle: u64, target: [u8; 16], port: u16) -> u64 {
    let address = u128::from_be_bytes(target);
    // SAFETY: register-only ABI call. No borrowed memory crosses the trap,
    // and the kernel checks the handle, protocol and endpoint before use.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_SOCKET_CONNECT6,
            [
                handle,
                (address >> 64) as u64,
                address as u64,
                port as u64,
                0,
                0,
            ],
        )
    }
}

pub fn socket_bind(handle: u64, port: u16) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_BIND, [handle, port as u64, 0, 0, 0, 0]) }
}

pub fn socket_listen(handle: u64, backlog: u64) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_LISTEN, [handle, backlog, 0, 0, 0, 0]) }
}

pub fn socket_accept(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_ACCEPT, [handle, 0, 0, 0, 0, 0]) }
}

pub fn socket_send(handle: u64, bytes: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SOCKET_SEND,
            [handle, bytes.as_ptr() as u64, bytes.len() as u64, 0, 0, 0],
        )
    }
}

pub fn socket_receive(handle: u64, output: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SOCKET_RECEIVE,
            [
                handle,
                output.as_mut_ptr() as u64,
                output.len() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn socket_status(handle: u64, status: &mut UserSocketStatus) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SOCKET_STATUS,
            [
                handle,
                status as *mut UserSocketStatus as u64,
                core::mem::size_of::<UserSocketStatus>() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn socket_wait(handle: u64, readiness: u64, timeout_ticks: u64) -> u64 {
    unsafe {
        syscall(
            SYSCALL_SOCKET_WAIT,
            [handle, readiness, timeout_ticks, 0, 0, 0],
        )
    }
}

pub fn socket_shutdown(handle: u64, direction: u64) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_SHUTDOWN, [handle, direction, 0, 0, 0, 0]) }
}

pub fn socket_close(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_SOCKET_CLOSE, [handle, 0, 0, 0, 0, 0]) }
}

pub fn read_file(path: &[u8], output: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_READ_FILE,
            [
                path.as_ptr() as u64,
                path.len() as u64,
                output.as_mut_ptr() as u64,
                output.len() as u64,
                0,
                0,
            ],
        )
    }
}

pub fn read_directory(handle: u64, cursor: u64, entry: &mut UserDirectoryEntry) -> u64 {
    unsafe {
        syscall(
            SYSCALL_READ_DIRECTORY,
            [
                handle,
                cursor,
                entry as *mut UserDirectoryEntry as u64,
                core::mem::size_of::<UserDirectoryEntry>() as u64,
                0,
                0,
            ],
        )
    }
}

pub fn open_file(path: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_OPEN_FILE,
            [path.as_ptr() as u64, path.len() as u64, 0, 0, 0, 0],
        )
    }
}

pub fn open_file_with_rights(path: &[u8], rights: u64) -> u64 {
    unsafe {
        syscall(
            SYSCALL_OPEN_FILE_WITH_RIGHTS,
            [path.as_ptr() as u64, path.len() as u64, rights, 0, 0, 0],
        )
    }
}

/// Read the available prefix and advance only by the returned byte count.
/// Empty output checks read authority, returns zero and leaves the cursor alone.
pub fn read_handle(handle: u64, output: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_READ_HANDLE,
            [
                handle,
                output.as_mut_ptr() as u64,
                output.len() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn stat_handle(handle: u64, stat: &mut UserFileStat) -> u64 {
    unsafe {
        syscall(
            SYSCALL_STAT_HANDLE,
            [
                handle,
                stat as *mut UserFileStat as u64,
                core::mem::size_of::<UserFileStat>() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

/// Write the prefix admitted by the file quota. A positive count acknowledges
/// that prefix's synchronous commit. Empty input checks write authority and
/// returns zero without a storage operation; it is not a durability checkpoint.
pub fn write_handle(handle: u64, input: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_WRITE_HANDLE,
            [handle, input.as_ptr() as u64, input.len() as u64, 0, 0, 0],
        )
    }
}

pub fn truncate_handle(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_TRUNCATE_HANDLE, [handle, 0, 0, 0, 0, 0]) }
}

pub fn create_directory(parent: u64, name: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_CREATE_DIRECTORY,
            [parent, name.as_ptr() as u64, name.len() as u64, 0, 0, 0],
        )
    }
}

pub fn remove_path(parent: u64, name: &[u8]) -> u64 {
    unsafe {
        syscall(
            SYSCALL_REMOVE_PATH,
            [parent, name.as_ptr() as u64, name.len() as u64, 0, 0, 0],
        )
    }
}

pub fn process_launch(supervisor: u64, image: u64, mode: u64) -> u64 {
    unsafe { syscall(SYSCALL_PROCESS_LAUNCH, [supervisor, image, mode, 0, 0, 0]) }
}

pub fn process_status(handle: u64, status: &mut UserProcessStatus) -> u64 {
    unsafe {
        syscall(
            SYSCALL_PROCESS_STATUS,
            [
                handle,
                status as *mut UserProcessStatus as u64,
                core::mem::size_of::<UserProcessStatus>() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

/// Pause dispatch while preserving pending I/O, timer deadlines and handles.
/// The owning process must negotiate FEATURE_PROCESS_PAUSE before use.
pub fn process_pause(handle: u64, paused: bool) -> u64 {
    // SAFETY: scalar arguments only. The kernel resolves the live child and parent.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_PROCESS_PAUSE,
            [handle, u64::from(paused), 0, 0, 0, 0],
        )
    }
}

pub fn process_kill(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_PROCESS_KILL, [handle, 0, 0, 0, 0, 0]) }
}

pub fn process_reap(handle: u64, status: &mut UserProcessStatus) -> u64 {
    unsafe {
        syscall(
            SYSCALL_PROCESS_REAP,
            [
                handle,
                status as *mut UserProcessStatus as u64,
                core::mem::size_of::<UserProcessStatus>() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub fn close_handle(handle: u64) -> u64 {
    unsafe { syscall(SYSCALL_CLOSE_HANDLE, [handle, 0, 0, 0, 0, 0]) }
}

pub fn wait_input(event: &mut UserInputEvent, mask: u64) -> u64 {
    wait_input_inner(event, mask, false)
}

/// Requires FEATURE_TIMED_INPUT. Zero means the next timer tick arrived
/// without input. Only a full event-size return updates the caller's event.
pub fn wait_input_tick(event: &mut UserInputEvent, mask: u64) -> u64 {
    wait_input_inner(event, mask, true)
}

fn wait_input_inner(event: &mut UserInputEvent, mask: u64, timed: bool) -> u64 {
    // SAFETY: exclusive event storage remains live until the wait returns.
    unsafe {
        syscall(
            SYSCALL_WAIT_INPUT,
            [
                event as *mut UserInputEvent as u64,
                core::mem::size_of::<UserInputEvent>() as u64,
                mask,
                u64::from(timed),
                0,
                0,
            ],
        )
    }
}

pub fn exit(status: u8) -> ! {
    unsafe {
        let _ = syscall(SYSCALL_EXIT, [status as u64, 0, 0, 0, 0, 0]);
    }
    loop {
        core::hint::spin_loop();
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn syscall(number: u64, args: [u64; 6]) -> u64 {
    let mut result = number;
    asm!(
        "int 0x80",
        inlateout("rax") result,
        in("rdi") args[0],
        in("rsi") args[1],
        in("rdx") args[2],
        in("r10") args[3],
        in("r8") args[4],
        in("r9") args[5],
    );
    result
}

#[cfg(not(target_arch = "x86_64"))]
unsafe fn syscall(_number: u64, _args: [u64; 6]) -> u64 {
    u64::MAX
}

/// Adopt a readable directory capability as this process's working directory.
/// Closing the supplied handle afterward does not discard the working directory.
pub fn set_working_directory(handle: u64) -> u64 {
    // SAFETY: only scalar values cross the synchronous syscall boundary; the
    // kernel validates the caller-owned handle kind, rights and generation.
    unsafe { syscall(SYSCALL_SET_WORKING_DIRECTORY, [handle, 0, 0, 0, 0, 0]) }
}

/// Copy the canonical working directory without a terminating NUL.
/// An undersized buffer returns an error without a partial copy.
pub fn working_directory(output: &mut [u8]) -> u64 {
    // SAFETY: the exclusive output slice stays live until the syscall returns.
    // The kernel validates the entire mapped range and capacity before copying.
    unsafe {
        syscall(
            SYSCALL_WORKING_DIRECTORY,
            [output.as_mut_ptr() as u64, output.len() as u64, 0, 0, 0, 0],
        )
    }
}

/// Open a named immutable program installed in INITRD.GRD. Close with close_handle.
pub fn executable_open(name: &[u8]) -> u64 {
    // SAFETY: name remains readable for the bounded synchronous copy-in.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_EXECUTABLE_OPEN,
            [name.as_ptr() as u64, name.len() as u64, 0, 0, 0, 0],
        )
    }
}

/// Launch with one nonempty file-path argument and READ access to that argument in the caller's cwd.
/// Returns a process handle for the existing status/kill/reap operations.
pub fn native_spawn(supervisor: u64, executable: u64, argument: &[u8]) -> u64 {
    // SAFETY: argument remains readable until the kernel owns its copied bytes.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_NATIVE_SPAWN,
            [
                supervisor,
                executable,
                argument.as_ptr() as u64,
                argument.len() as u64,
                0,
                0,
            ],
        )
    }
}

pub use genos_abi::{UserSpawnRequest, USER_FEATURE_SPAWN_EXPLICIT as FEATURE_SPAWN_EXPLICIT};

/// Requires USER_FEATURE_SPAWN_EXPLICIT. Success moves all three stdio handles
/// exclusively and returns a process capability; failure leaves them with us.
pub fn spawn_explicit(supervisor: u64, request: &UserSpawnRequest) -> u64 {
    let bytes = request.encode();
    // SAFETY: the complete pointer-free wire record stays readable throughout
    // synchronous copy-in. The kernel owns it before deferring construction.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_SPAWN_EXPLICIT,
            [
                supervisor,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                0,
                0,
                0,
            ],
        )
    }
}

pub use genos_abi::USER_FEATURE_SPAWN_GRANTED as FEATURE_SPAWN_GRANTED;

/// As spawn_explicit, with a non-snapshot regular file (zero to omit)
/// copied as READ into RCX and/or a writable READ|MANAGE directory.
/// Check FEATURE_SPAWN_GRANTED first. Both source handles stay with the caller.
pub fn spawn_granted(
    supervisor: u64,
    request: &UserSpawnRequest,
    file: u64,
    writable: bool,
) -> u64 {
    let bytes = request.encode();
    // SAFETY: the fixed record remains live and readable until synchronous
    // copy-in completes. No pointer is retained by deferred launch.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_SPAWN_GRANTED,
            [
                supervisor,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                file,
                writable as u64,
                0,
            ],
        )
    }
}

/// Decode startup bytes supplied at entry in RSI, with length RDX. The caller
/// obtains a slice using its entry convention; decoding never borrows strings
/// from the parent. Executable/directory fields are zero and confer no handles.
pub fn spawn_startup(bytes: &[u8]) -> Option<UserSpawnRequest> {
    let bytes: &[u8; genos_abi::native_spawn::SIZE] = bytes.try_into().ok()?;
    let record = UserSpawnRequest::decode(bytes);
    (record.executable == 0 && record.directory == 0 && record.strings().is_some())
        .then_some(record)
}

/// Atomically move stdin/stdout into a native child before it becomes runnable.
/// The entry receives `(token, argument, length, reader, writer)` using the C ABI.
pub fn pipeline_spawn(
    supervisor: u64,
    executable: u64,
    argument: &[u8],
    reader: u64,
    writer: u64,
) -> u64 {
    // SAFETY: argument stays readable until synchronous owned copy-in completes.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_PIPELINE_SPAWN,
            [
                supervisor,
                executable,
                argument.as_ptr() as u64,
                argument.len() as u64,
                reader,
                writer,
            ],
        )
    }
}

pub use genos_abi::{
    UserStreamPair, USER_FEATURE_PIPELINES as FEATURE_PIPELINES,
    USER_FEATURE_STREAMS as FEATURE_STREAMS, USER_STREAM_BUFFER_CAPACITY as STREAM_BUFFER_CAPACITY,
    USER_STREAM_HANDLE_CAPACITY as STREAM_HANDLE_CAPACITY, USER_STREAM_IO_MAX as STREAM_IO_MAX,
    USER_STREAM_WAIT_MAX_TICKS as STREAM_WAIT_MAX_TICKS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamError {
    InvalidArgument,
    Unavailable,
    WouldBlock,
    TimedOut,
    BrokenPeer,
    Canceled,
    Unexpected(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamReadiness {
    Pending,
    Ready,
    Eof,
    BrokenPeer,
    Closed,
}

fn stream_result(value: u64) -> Result<u64, StreamError> {
    match value {
        genos_abi::USER_ERROR_INVALID_ARGUMENT => Err(StreamError::InvalidArgument),
        genos_abi::USER_ERROR_UNAVAILABLE => Err(StreamError::Unavailable),
        genos_abi::USER_ERROR_WOULD_BLOCK => Err(StreamError::WouldBlock),
        genos_abi::USER_ERROR_TIMED_OUT => Err(StreamError::TimedOut),
        genos_abi::USER_ERROR_BROKEN_PEER => Err(StreamError::BrokenPeer),
        genos_abi::USER_ERROR_CANCELED => Err(StreamError::Canceled),
        genos_abi::USER_ERROR_UNKNOWN_SYSCALL | genos_abi::USER_ERROR_UNSUPPORTED_VERSION => {
            Err(StreamError::Unexpected(value))
        }
        _ => Ok(value),
    }
}

fn stream_unit(value: u64) -> Result<(), StreamError> {
    match stream_result(value)? {
        0 => Ok(()),
        other => Err(StreamError::Unexpected(other)),
    }
}

/// Requires the optional FEATURE_STREAMS extension. Both ends belong to the caller.
pub fn stream_create() -> Result<UserStreamPair, StreamError> {
    let mut pair = UserStreamPair::empty();
    // SAFETY: the exclusively borrowed stack pair stays live until the synchronous
    // copy-out returns; the kernel validates its exact size and mapped range.
    let result = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_CREATE,
            [
                &mut pair as *mut UserStreamPair as u64,
                core::mem::size_of::<UserStreamPair>() as u64,
                0,
                0,
                0,
                0,
            ],
        )
    };
    stream_unit(result)?;
    Ok(pair)
}

/// Returns a partial count; zero means EOF for a nonempty buffer.
pub fn stream_read(handle: u64, output: &mut [u8]) -> Result<usize, StreamError> {
    // SAFETY: the exclusive output slice stays live until the synchronous copy-out
    // returns; the kernel validates capacity, mapped range and stream authority.
    let value = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_READ,
            [
                handle,
                output.as_mut_ptr() as u64,
                output.len() as u64,
                0,
                0,
                0,
            ],
        )
    };
    stream_count(value, output.len())
}

/// Publishes only the returned prefix. A full live stream returns WouldBlock.
pub fn stream_write(handle: u64, bytes: &[u8]) -> Result<usize, StreamError> {
    // SAFETY: the immutable input slice remains readable until synchronous copy-in
    // returns; the kernel validates length, mapped range and stream authority.
    let value = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_WRITE,
            [handle, bytes.as_ptr() as u64, bytes.len() as u64, 0, 0, 0],
        )
    };
    stream_count(value, bytes.len())
}

fn stream_count(value: u64, capacity: usize) -> Result<usize, StreamError> {
    let count = stream_result(value)?;
    if count <= capacity as u64 {
        Ok(count as usize)
    } else {
        Err(StreamError::Unexpected(count))
    }
}

fn stream_readiness(value: u64) -> Result<StreamReadiness, StreamError> {
    match stream_result(value)? {
        genos_abi::USER_STREAM_PENDING => Ok(StreamReadiness::Pending),
        genos_abi::USER_STREAM_READY => Ok(StreamReadiness::Ready),
        genos_abi::USER_STREAM_EOF => Ok(StreamReadiness::Eof),
        genos_abi::USER_STREAM_BROKEN_PEER => Ok(StreamReadiness::BrokenPeer),
        genos_abi::USER_STREAM_CLOSED => Ok(StreamReadiness::Closed),
        other => Err(StreamError::Unexpected(other)),
    }
}

/// Zero ticks polls; positive ticks bound a cancelable scheduler wait.
pub fn stream_wait(handle: u64, timeout_ticks: u64) -> Result<StreamReadiness, StreamError> {
    // SAFETY: only scalar values cross the syscall boundary; the kernel validates
    // the caller-owned capabilities and retains no user pointers.
    let value = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_WAIT,
            [handle, timeout_ticks, 0, 0, 0, 0],
        )
    };
    stream_readiness(value)
}

/// Cancel the active stream wait of a child named by a Process capability.
pub fn stream_cancel(process_handle: u64) -> Result<(), StreamError> {
    // SAFETY: only scalar values cross the syscall boundary; the kernel validates
    // the caller-owned capabilities and retains no user pointers.
    let value = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_CANCEL,
            [process_handle, 0, 0, 0, 0, 0],
        )
    };
    stream_unit(value)
}

/// Move exclusive stream authority into a child; the opaque value is unchanged.
pub fn stream_grant(process_handle: u64, handle: u64) -> Result<(), StreamError> {
    // SAFETY: only scalar values cross the syscall boundary; the kernel validates
    // the caller-owned capabilities and retains no user pointers.
    let value = unsafe {
        syscall(
            genos_abi::USER_SYSCALL_STREAM_GRANT,
            [process_handle, handle, 0, 0, 0, 0],
        )
    };
    stream_unit(value)
}

pub fn stream_close(handle: u64) -> Result<(), StreamError> {
    stream_unit(close_handle(handle))
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn startup_decoding_rejects_partial_and_parent_authority() {
        let mut record = UserSpawnRequest::empty();
        assert!(record.set_strings(&[b"", b"a b"], Some(&[])));
        assert_eq!(spawn_startup(&record.encode()), Some(record));
        assert!(spawn_startup(&record.encode()[..751]).is_none());
        record.executable = 1;
        assert!(spawn_startup(&record.encode()).is_none());
        record.executable = 0;
        record.directory = 1;
        assert!(spawn_startup(&record.encode()).is_none());
    }

    #[test]
    fn stream_results_preserve_errors_and_bound_counts() {
        for (raw, error) in [
            (
                genos_abi::USER_ERROR_INVALID_ARGUMENT,
                StreamError::InvalidArgument,
            ),
            (genos_abi::USER_ERROR_UNAVAILABLE, StreamError::Unavailable),
            (genos_abi::USER_ERROR_WOULD_BLOCK, StreamError::WouldBlock),
            (genos_abi::USER_ERROR_TIMED_OUT, StreamError::TimedOut),
            (genos_abi::USER_ERROR_BROKEN_PEER, StreamError::BrokenPeer),
            (genos_abi::USER_ERROR_CANCELED, StreamError::Canceled),
        ] {
            assert_eq!(stream_count(raw, 128), Err(error));
            assert_eq!(stream_readiness(raw), Err(error));
            assert_eq!(stream_unit(raw), Err(error));
        }
        assert_eq!(stream_count(0, 0), Ok(0));
        assert_eq!(stream_count(32, 128), Ok(32));
        assert_eq!(stream_count(129, 128), Err(StreamError::Unexpected(129)));
        assert_eq!(stream_unit(1), Err(StreamError::Unexpected(1)));
        assert_eq!(stream_readiness(0), Ok(StreamReadiness::Pending));
        assert_eq!(stream_readiness(1), Ok(StreamReadiness::Ready));
        assert_eq!(stream_readiness(2), Ok(StreamReadiness::Eof));
        assert_eq!(stream_readiness(3), Ok(StreamReadiness::BrokenPeer));
        assert_eq!(stream_readiness(4), Ok(StreamReadiness::Closed));
        assert_eq!(stream_readiness(5), Err(StreamError::Unexpected(5)));
    }
}

/// Request ordered shutdown (0) or reboot (1). Requires FEATURE_POWER and the
/// non-delegable local console supervisor capability. An accepted call never
/// resumes the caller; a denied or malformed request returns an error.
pub fn power(supervisor: u64, action: u64) -> u64 {
    // SAFETY: scalar-only trap; no user memory is borrowed or dereferenced.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_POWER,
            [supervisor, action, 0, 0, 0, 0],
        )
    }
}
pub use genos_abi::{
    USER_FEATURE_POWER as FEATURE_POWER, USER_POWER_REBOOT as POWER_REBOOT,
    USER_POWER_SHUTDOWN as POWER_SHUTDOWN,
};

/// Requires FEATURE_PROCESS_QUOTA. Returns the actual child-record admission
/// limit on get/set, or an ABI error. Zero disables new children.
pub const FEATURE_PROCESS_QUOTA: u64 = genos_abi::USER_FEATURE_PROCESS_QUOTA;
pub fn process_quota(supervisor: u64, limit: Option<u64>) -> u64 {
    let operation = if limit.is_some() {
        genos_abi::USER_PROCESS_QUOTA_SET
    } else {
        genos_abi::USER_PROCESS_QUOTA_GET
    };
    // SAFETY: only scalar ABI arguments cross the existing syscall trap; no
    // pointer or borrowed reference is exposed. The kernel validates both the
    // current owner's lifecycle authority and the requested admission limit.
    unsafe {
        syscall(
            genos_abi::USER_SYSCALL_PROCESS_QUOTA,
            [supervisor, operation, limit.unwrap_or(0), 0, 0, 0],
        )
    }
}
