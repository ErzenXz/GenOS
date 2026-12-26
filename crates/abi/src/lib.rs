#![no_std]

pub mod boot_memory;
pub mod native_spawn;
pub use native_spawn::UserSpawnRequest;

pub const BOOT_INFO_MAGIC: u64 = 0x4745_4e4f_535f_4249; // GENOS_BI
pub const BOOT_INFO_VERSION: u32 = 1;
pub const BOOTLOADER_VERSION: u32 = 1;
pub const MAX_MEMORY_REGIONS: usize = 256;
pub const MAX_CMDLINE_LEN: usize = 128;
pub const USER_ABI_VERSION: u64 = 19;
pub const USER_IMAGE_LAYOUT_VERSION: u64 = 2;
pub const USER_EXECUTABLE_PAGE_CAPACITY: u64 = 8;
pub const USER_SYSCALL_PING: u64 = 0;
pub const USER_SYSCALL_ABI_VERSION: u64 = 1;
pub const USER_SYSCALL_EXIT: u64 = 2;
pub const USER_SYSCALL_YIELD: u64 = 3;
pub const USER_SYSCALL_REPORT: u64 = 4;
pub const USER_SYSCALL_WRITE: u64 = 5;
pub const USER_SYSCALL_SLEEP: u64 = 6;
/// Reserved: legacy direct-PID send, removed in ABI 9 and never reassigned.
pub const USER_SYSCALL_SEND: u64 = 7;
/// Reserved: legacy inbox receive, removed in ABI 9 and never reassigned.
pub const USER_SYSCALL_RECEIVE: u64 = 8;
pub const USER_SYSCALL_WAIT_CHILD: u64 = 9;
pub const USER_SYSCALL_SYSTEM_INFO: u64 = 10;
pub const USER_SYSCALL_READ_FILE: u64 = 11;
pub const USER_SYSCALL_OPEN_FILE: u64 = 12;
pub const USER_SYSCALL_READ_HANDLE: u64 = 13;
pub const USER_SYSCALL_STAT_HANDLE: u64 = 14;
pub const USER_SYSCALL_CLOSE_HANDLE: u64 = 15;
pub const USER_SYSCALL_OPEN_FILE_WITH_RIGHTS: u64 = 16;
pub const USER_SYSCALL_WRITE_HANDLE: u64 = 17;
pub const USER_SYSCALL_WAIT_INPUT: u64 = 18;
pub const USER_SYSCALL_CREATE_ENDPOINT: u64 = 19;
pub const USER_SYSCALL_CONNECT_ENDPOINT: u64 = 20;
pub const USER_SYSCALL_SEND_ENDPOINT: u64 = 21;
pub const USER_SYSCALL_RECEIVE_ENDPOINT: u64 = 22;
pub const USER_SYSCALL_CLOSE_ENDPOINT: u64 = 23;
pub const USER_SYSCALL_CONSOLE_WRITE: u64 = 24;
pub const USER_SYSCALL_CONSOLE_SET_INPUT: u64 = 25;
pub const USER_SYSCALL_CONSOLE_CLEAR: u64 = 26;
pub const USER_SYSCALL_READ_DIRECTORY: u64 = 27;
pub const USER_SYSCALL_TRUNCATE_HANDLE: u64 = 28;
pub const USER_SYSCALL_PROCESS_LAUNCH: u64 = 29;
pub const USER_SYSCALL_PROCESS_STATUS: u64 = 30;
pub const USER_SYSCALL_PROCESS_KILL: u64 = 31;
pub const USER_SYSCALL_PROCESS_REAP: u64 = 32;
pub const USER_SYSCALL_CREATE_DIRECTORY: u64 = 33;
pub const USER_SYSCALL_REMOVE_PATH: u64 = 34;
pub const USER_SYSCALL_NETWORK_CONFIG: u64 = 35;
pub const USER_SYSCALL_UDP_EXCHANGE: u64 = 36;
pub const USER_SYSCALL_TCP_EXCHANGE: u64 = 37;
pub const USER_SYSCALL_SOCKET_OPEN: u64 = 38;
pub const USER_SYSCALL_SOCKET_CONNECT: u64 = 39;
pub const USER_SYSCALL_SOCKET_SEND: u64 = 40;
pub const USER_SYSCALL_SOCKET_RECEIVE: u64 = 41;
pub const USER_SYSCALL_SOCKET_STATUS: u64 = 42;
pub const USER_SYSCALL_SOCKET_SHUTDOWN: u64 = 43;
pub const USER_SYSCALL_SOCKET_CLOSE: u64 = 44;
pub const USER_SYSCALL_SOCKET_BIND: u64 = 45;
pub const USER_SYSCALL_SOCKET_LISTEN: u64 = 46;
pub const USER_SYSCALL_SOCKET_ACCEPT: u64 = 47;
pub const USER_SYSCALL_SOCKET_WAIT: u64 = 48;
pub const USER_SYSCALL_SET_WORKING_DIRECTORY: u64 = 49;
pub const USER_SYSCALL_WORKING_DIRECTORY: u64 = 50;
pub const USER_SYSCALL_CHECK_COMPATIBILITY: u64 = 51;
pub const USER_SYSCALL_HEAP_MAP: u64 = 52;
pub const USER_SYSCALL_HEAP_UNMAP: u64 = 53;
/// Additive storage-program extension: immutable initrd executable handles.
pub const USER_SYSCALL_EXECUTABLE_OPEN: u64 = 54;
pub const USER_SYSCALL_NATIVE_SPAWN: u64 = 55;
/// Optional, additive ABI 19 byte streams; close through call 15.
pub const USER_SYSCALL_STREAM_CREATE: u64 = 56;
pub const USER_SYSCALL_STREAM_READ: u64 = 57;
pub const USER_SYSCALL_STREAM_WRITE: u64 = 58;
pub const USER_SYSCALL_STREAM_WAIT: u64 = 59;
pub const USER_SYSCALL_STREAM_CANCEL: u64 = 60;
pub const USER_SYSCALL_STREAM_GRANT: u64 = 61;
/// Optional additive ABI 19 extension: one bounded, atomic file publication.
pub const USER_SYSCALL_FILE_TOOL: u64 = 62;
/// Complete capability-explicit request, separate from the call-55 adapter.
pub const USER_SYSCALL_SPAWN_EXPLICIT: u64 = 63;
pub const USER_FEATURE_SPAWN_EXPLICIT: u64 = 16;
pub const USER_FEATURE_FILE_TOOLS: u64 = 8;
/// Optional atomic two-stream native launch; entry receives reader in RCX, writer in R8.
pub const USER_SYSCALL_PIPELINE_SPAWN: u64 = 64;
pub const USER_FEATURE_PIPELINES: u64 = 32;
/// Optional bounded console interruption latch; no user-memory copy-out.
pub const USER_SYSCALL_CONSOLE_INTERRUPT: u64 = 65;
pub const USER_FEATURE_CONSOLE_INTERRUPT: u64 = 64;
pub const USER_CONSOLE_INTERRUPT_ARM: u64 = 0;
pub const USER_CONSOLE_INTERRUPT_TAKE: u64 = 1;
pub const USER_CONSOLE_INTERRUPT_DISARM: u64 = 2;
/// Ordered machine power request using the local shell supervisor capability.
pub const USER_SYSCALL_POWER: u64 = 66;
pub const USER_FEATURE_POWER: u64 = 128;
/// Optional serial input policy, restored when its exact console owner retires.
pub const USER_SYSCALL_CONSOLE_MODE: u64 = 67;
pub const USER_FEATURE_CONSOLE_MODE: u64 = 256;
/// Lifecycle-authorized per-owner child-record admission quota (get/set).
pub const USER_SYSCALL_PROCESS_QUOTA: u64 = 68;
pub const USER_FEATURE_PROCESS_QUOTA: u64 = 512;
/// WAIT_INPUT argument four may request a one-tick wait. Zero still blocks.
pub const USER_FEATURE_TIMED_INPUT: u64 = 1024;
/// Whole seconds on the kernel's logical timer since initialization.
pub const USER_SYSCALL_UPTIME: u64 = 69;
pub const USER_FEATURE_UPTIME: u64 = 2048;
/// Suspend or restore scheduling of a live child selected by a process handle.
pub const USER_SYSCALL_PROCESS_PAUSE: u64 = 70;
/// Spawn with optional regular-file READ and writable scope grants.
pub const USER_SYSCALL_SPAWN_GRANTED: u64 = 71;
pub const USER_FEATURE_SPAWN_GRANTED: u64 = 16384;
/// Non-secret DNS transaction tag. Not a random-number API.
pub const USER_SYSCALL_DNS_ID: u64 = 72;
pub const USER_FEATURE_DNS_ID: u64 = 32768;
pub const USER_FEATURE_PROCESS_PAUSE: u64 = 4096;
/// Armed shell can enroll one owned pipeline process per console_mode call.
pub const USER_FEATURE_FOREGROUND: u64 = 8192;
pub const USER_CONSOLE_MODE_DELEGATE: u64 = 2;
/// UDP6 connect takes the high and low network-order address words, then port.
pub const USER_SYSCALL_SOCKET_CONNECT6: u64 = 73;
pub const USER_FEATURE_UDP6: u64 = 65536;
pub const USER_SOCKET_PROTOCOL_UDP6: u64 = 6;
/// Stored images declare this to request a bounded TCP listener at native
/// launch. Images declaring no network feature receive no socket authority.
pub const USER_FEATURE_NATIVE_LISTENER: u64 = 131072;
pub const USER_PROCESS_QUOTA_GET: u64 = 0;
pub const USER_PROCESS_QUOTA_SET: u64 = 1;
pub const USER_CONSOLE_MODE_GET: u64 = 0;
pub const USER_CONSOLE_MODE_SET: u64 = 1;
pub const USER_CONSOLE_MODE_ECHO: u64 = 1;
pub const USER_CONSOLE_MODE_LITERAL: u64 = 2;
pub const USER_POWER_SHUTDOWN: u64 = 0;
pub const USER_POWER_REBOOT: u64 = 1;
pub const USER_FILE_TOOL_COPY: u64 = 0;
pub const USER_FILE_TOOL_MOVE: u64 = 1;
pub const USER_FILE_TOOL_REPLACE: u64 = 2;
pub const USER_FILE_TOOL_APPEND: u64 = 3;
pub const USER_FILE_TOOL_DELETE: u64 = 4;
pub const USER_FEATURE_STREAMS: u64 = 4;
pub const USER_STREAM_IO_MAX: usize = 128;
pub const USER_STREAM_CAPACITY: usize = 8;
pub const USER_STREAM_BUFFER_CAPACITY: usize = 32;
pub const USER_STREAM_HANDLE_CAPACITY: u64 = 4;
pub const USER_STREAM_WAIT_MAX_TICKS: u64 = 10_000;
pub const USER_STREAM_PENDING: u64 = 0;
pub const USER_STREAM_READY: u64 = 1;
pub const USER_STREAM_EOF: u64 = 2;
pub const USER_STREAM_BROKEN_PEER: u64 = 3;
pub const USER_STREAM_CLOSED: u64 = 4;
pub const USER_FEATURE_STORED_PROGRAMS: u64 = 2;
/// Optional, additive ABI 19 extension. Check before using calls 52–53.
pub const USER_FEATURE_OWNED_HEAP: u64 = 1;
pub const USER_FEATURES: u64 = USER_FEATURE_OWNED_HEAP
    | USER_FEATURE_STORED_PROGRAMS
    | USER_FEATURE_STREAMS
    | USER_FEATURE_FILE_TOOLS
    | USER_FEATURE_SPAWN_EXPLICIT
    | USER_FEATURE_PIPELINES
    | USER_FEATURE_CONSOLE_INTERRUPT
    | USER_FEATURE_POWER
    | USER_FEATURE_CONSOLE_MODE
    | USER_FEATURE_PROCESS_QUOTA
    | USER_FEATURE_TIMED_INPUT
    | USER_FEATURE_UPTIME
    | USER_FEATURE_PROCESS_PAUSE
    | USER_FEATURE_FOREGROUND
    | USER_FEATURE_SPAWN_GRANTED
    | USER_FEATURE_DNS_ID
    | USER_FEATURE_UDP6
    | USER_FEATURE_NATIVE_LISTENER;
pub const USER_HEAP_PAGE_CAPACITY: u64 = 32;
pub const USER_CONSOLE_LINE_OUTPUT: u64 = 0;
pub const USER_CONSOLE_LINE_PROMPT: u64 = 1;
pub const USER_CONSOLE_LINE_ERROR: u64 = 2;
pub const USER_CONSOLE_LINE_STATUS: u64 = 3;
pub const USER_CONSOLE_TEXT_MAX: usize = 80;
pub const USER_MESSAGE_CAPACITY: u64 = 4;
pub const USER_CHANNEL_MESSAGE_SIZE: u64 = core::mem::size_of::<UserChannelMessage>() as u64;
pub const USER_ENDPOINT_HANDLE_CAPACITY: u64 = 4;
pub const USER_ENDPOINT_QUEUE_CAPACITY: usize = 4;
pub const USER_FILE_READ_MAX: usize = 128;
pub const USER_FILE_WRITE_MAX: usize = 128;
pub const USER_FILE_HANDLE_CAPACITY: u64 = 4;
pub const USER_SOCKET_HANDLE_CAPACITY: u64 = 4;
pub const USER_SOCKET_BUFFER_CAPACITY: u64 = 128;
pub const USER_SOCKET_PROTOCOL_UDP: u64 = 1;
pub const USER_SOCKET_PROTOCOL_TCP_STREAM: u64 = 2;
/// Bounded IPv4 echo transactions; connect uses the reserved port sentinel 1.
pub const USER_SOCKET_PROTOCOL_ICMP_ECHO: u64 = 3;
pub const USER_ICMP_ECHO_PORT: u16 = 1;
pub const USER_SOCKET_STATE_OPEN: u64 = 1;
pub const USER_SOCKET_STATE_CONNECTING: u64 = 2;
pub const USER_SOCKET_STATE_ESTABLISHED: u64 = 3;
pub const USER_SOCKET_STATE_READ_CLOSED: u64 = 4;
pub const USER_SOCKET_STATE_WRITE_CLOSED: u64 = 5;
pub const USER_SOCKET_STATE_CLOSED: u64 = 6;
pub const USER_SOCKET_STATE_FAILED: u64 = 7;
pub const USER_SOCKET_STATE_BOUND: u64 = 8;
pub const USER_SOCKET_STATE_LISTENING: u64 = 9;
pub const USER_SOCKET_READY_READABLE: u64 = 1;
pub const USER_SOCKET_READY_WRITABLE: u64 = 2;
pub const USER_SOCKET_READY_CONNECTED: u64 = 4;
pub const USER_SOCKET_READY_CLOSED: u64 = 8;
pub const USER_SOCKET_READY_ERROR: u64 = 16;
pub const USER_SOCKET_READY_ACCEPT: u64 = 32;
pub const USER_SOCKET_READY_MASK: u64 = USER_SOCKET_READY_READABLE
    | USER_SOCKET_READY_WRITABLE
    | USER_SOCKET_READY_CONNECTED
    | USER_SOCKET_READY_CLOSED
    | USER_SOCKET_READY_ERROR
    | USER_SOCKET_READY_ACCEPT;
pub const USER_SOCKET_WAIT_MAX_TICKS: u64 = 10_000;
pub const USER_SOCKET_LISTENER_BACKLOG_CAPACITY: u64 = 2;
pub const USER_SOCKET_LISTENER_PORT_MIN: u64 = 1024;
pub const USER_SOCKET_SHUTDOWN_READ: u64 = 1;
pub const USER_SOCKET_SHUTDOWN_WRITE: u64 = 2;
pub const USER_SOCKET_SHUTDOWN_BOTH: u64 = USER_SOCKET_SHUTDOWN_READ | USER_SOCKET_SHUTDOWN_WRITE;
pub const USER_PROCESS_HANDLE_CAPACITY: u64 = 8;
pub const USER_PROCESS_IMAGE_INIT: u64 = 1;
pub const USER_PROCESS_MODE_NORMAL: u64 = 0;
pub const USER_PROCESS_MODE_HOLD: u64 = 1;
pub const USER_PROCESS_STATE_READY: u64 = 1;
pub const USER_PROCESS_STATE_SLEEPING: u64 = 2;
pub const USER_PROCESS_STATE_WAITING: u64 = 3;
pub const USER_PROCESS_STATE_EXITED: u64 = 4;
pub const USER_PROCESS_STATE_FAULTED: u64 = 5;
pub const USER_PROCESS_STATE_KILLED: u64 = 6;
pub const USER_PROCESS_STATE_PAUSED: u64 = 7;
pub const USER_PATH_MAX: usize = 64;
pub const USER_DIRECTORY_NAME_MAX: usize = 64;
pub const USER_FILE_KIND_REGULAR: u64 = 1;
pub const USER_FILE_KIND_DIRECTORY: u64 = 2;
pub const USER_FILE_RIGHT_READ: u64 = 1;
pub const USER_FILE_RIGHT_WRITE: u64 = 2;
pub const USER_FILE_RIGHT_MANAGE: u64 = 4;
pub const USER_FILE_RIGHTS_MASK: u64 =
    USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE | USER_FILE_RIGHT_MANAGE;
pub const USER_WRITABLE_PREFIX: &str = "/USER/";
pub const USER_INPUT_MASK_KEYBOARD: u64 = 1;
pub const USER_INPUT_MASK_POINTER: u64 = 2;
pub const USER_INPUT_MASK_ALL: u64 = USER_INPUT_MASK_KEYBOARD | USER_INPUT_MASK_POINTER;
pub const USER_INPUT_KIND_KEY: u64 = 1;
pub const USER_INPUT_KIND_POINTER_MOVE: u64 = 2;
pub const USER_INPUT_KIND_POINTER_BUTTON: u64 = 3;
pub const USER_KEY_CHAR: u64 = 1;
pub const USER_KEY_ENTER: u64 = 2;
pub const USER_KEY_BACKSPACE: u64 = 3;
pub const USER_KEY_ESCAPE: u64 = 4;
pub const USER_KEY_TAB: u64 = 5;
pub const USER_KEY_ARROW_UP: u64 = 6;
pub const USER_KEY_ARROW_DOWN: u64 = 7;
pub const USER_KEY_ARROW_LEFT: u64 = 8;
pub const USER_KEY_ARROW_RIGHT: u64 = 9;
pub const USER_KEY_HOME: u64 = 10;
pub const USER_KEY_END: u64 = 11;
pub const USER_KEY_DELETE: u64 = 12;
pub const USER_KEY_CANCEL: u64 = 13;
pub const USER_POINTER_BUTTON_LEFT: u64 = 1;
pub const USER_POINTER_BUTTON_RIGHT: u64 = 2;
pub const USER_POINTER_BUTTON_MIDDLE: u64 = 4;
pub const USER_ERROR_UNKNOWN_SYSCALL: u64 = u64::MAX;
pub const USER_ERROR_INVALID_ARGUMENT: u64 = u64::MAX - 1;
pub const USER_ERROR_UNAVAILABLE: u64 = u64::MAX - 2;
pub const USER_ERROR_WOULD_BLOCK: u64 = u64::MAX - 3;
pub const USER_ERROR_TIMED_OUT: u64 = u64::MAX - 4;
pub const USER_ERROR_UNSUPPORTED_VERSION: u64 = u64::MAX - 5;
pub const USER_ERROR_BROKEN_PEER: u64 = u64::MAX - 6;
pub const USER_ERROR_CANCELED: u64 = u64::MAX - 7;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserStreamPair {
    pub reader: u64,
    pub writer: u64,
}

impl UserStreamPair {
    pub const fn empty() -> Self {
        Self {
            reader: 0,
            writer: 0,
        }
    }
}
pub const USER_PAGE_SIZE: u64 = 4096;
pub const USER_TIMER_HZ: u64 = 100;
pub const USER_PING_REPLY: u64 = 0x4745_4e4f_535f_4f4b;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserNetworkConfig {
    pub address: u32,
    pub subnet: u32,
    pub gateway: u32,
    pub dns: u32,
    pub mac: [u8; 6],
    pub reserved: [u8; 2],
}

impl UserNetworkConfig {
    pub const fn empty() -> Self {
        Self {
            address: 0,
            subnet: 0,
            gateway: 0,
            dns: 0,
            mac: [0; 6],
            reserved: [0; 2],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserSocketStatus {
    pub protocol: u64,
    pub state: u64,
    pub readiness: u64,
    pub queued_send: u64,
    pub queued_receive: u64,
}

impl UserSocketStatus {
    pub const fn empty() -> Self {
        Self {
            protocol: 0,
            state: 0,
            readiness: 0,
            queued_send: 0,
            queued_receive: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserProcessHeader {
    pub token: u64,
    pub preemptions: u64,
}

impl UserProcessHeader {
    pub const fn empty() -> Self {
        Self {
            token: 0,
            preemptions: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserSystemInfo {
    pub abi_version: u64,
    pub page_size: u64,
    pub timer_hz: u64,
    pub message_capacity: u64,
    pub max_file_read: u64,
    pub file_handle_capacity: u64,
    pub max_file_write: u64,
    pub input_event_size: u64,
    pub input_mask: u64,
    pub endpoint_handle_capacity: u64,
    pub channel_message_size: u64,
    pub directory_entry_size: u64,
    pub max_path_length: u64,
    pub process_status_size: u64,
    pub process_handle_capacity: u64,
    pub image_layout_version: u64,
    pub executable_page_capacity: u64,
    pub socket_handle_capacity: u64,
    pub socket_buffer_capacity: u64,
    pub socket_status_size: u64,
}

impl UserSystemInfo {
    pub const fn empty() -> Self {
        Self {
            abi_version: 0,
            page_size: 0,
            timer_hz: 0,
            message_capacity: 0,
            max_file_read: 0,
            file_handle_capacity: 0,
            max_file_write: 0,
            input_event_size: 0,
            input_mask: 0,
            endpoint_handle_capacity: 0,
            channel_message_size: 0,
            directory_entry_size: 0,
            max_path_length: 0,
            process_status_size: 0,
            process_handle_capacity: 0,
            image_layout_version: 0,
            executable_page_capacity: 0,
            socket_handle_capacity: 0,
            socket_buffer_capacity: 0,
            socket_status_size: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserProcessStatus {
    pub instance_id: u64,
    pub task_id: u64,
    pub runtime_pid: u64,
    pub state: u64,
    pub exit_code: u64,
    pub fault_vector: u64,
    pub preemptions: u64,
    pub reserved: u64,
}

impl UserProcessStatus {
    pub const fn empty() -> Self {
        Self {
            instance_id: 0,
            task_id: 0,
            runtime_pid: 0,
            state: 0,
            exit_code: 0,
            fault_vector: 0,
            preemptions: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserDirectoryEntry {
    pub kind: u64,
    pub size: u64,
    pub name_length: u64,
    pub reserved: u64,
    pub name: [u8; USER_DIRECTORY_NAME_MAX],
}

impl UserDirectoryEntry {
    pub const fn empty() -> Self {
        Self {
            kind: 0,
            size: 0,
            name_length: 0,
            reserved: 0,
            name: [0; USER_DIRECTORY_NAME_MAX],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserChannelMessage {
    pub sender_pid: u64,
    pub value: u64,
}

impl UserChannelMessage {
    pub const fn empty() -> Self {
        Self {
            sender_pid: 0,
            value: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserInputEvent {
    pub kind: u64,
    pub code: u64,
    pub value0: i64,
    pub value1: i64,
}

impl UserInputEvent {
    pub const fn empty() -> Self {
        Self {
            kind: 0,
            code: 0,
            value0: 0,
            value1: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserFileStat {
    pub size: u64,
    pub offset: u64,
    pub kind: u64,
    pub rights: u64,
}

impl UserFileStat {
    pub const fn empty() -> Self {
        Self {
            size: 0,
            offset: 0,
            kind: 0,
            rights: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BootInfo {
    pub magic: u64,
    pub version: u32,
    pub bootloader_version: u32,
    pub framebuffer: FramebufferInfo,
    pub memory_map: MemoryMapInfo,
    pub initrd: InitrdInfo,
    pub cmdline_len: u32,
    pub cmdline: [u8; MAX_CMDLINE_LEN],
}

impl BootInfo {
    pub const fn empty() -> Self {
        Self {
            magic: BOOT_INFO_MAGIC,
            version: BOOT_INFO_VERSION,
            bootloader_version: BOOTLOADER_VERSION,
            framebuffer: FramebufferInfo::empty(),
            memory_map: MemoryMapInfo::empty(),
            initrd: InitrdInfo { base: 0, size: 0 },
            cmdline_len: 0,
            cmdline: [0; MAX_CMDLINE_LEN],
        }
    }

    pub fn set_cmdline(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let len = bytes.len().min(MAX_CMDLINE_LEN);
        self.cmdline[..len].copy_from_slice(&bytes[..len]);
        self.cmdline_len = len as u32;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FramebufferInfo {
    pub base: u64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixel_format: PixelFormat,
}

impl FramebufferInfo {
    pub const fn empty() -> Self {
        Self {
            base: 0,
            size: 0,
            width: 0,
            height: 0,
            stride: 0,
            pixel_format: PixelFormat::Bgr,
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PixelFormat {
    Rgb = 0,
    Bgr = 1,
    Bitmask = 2,
    Unknown = 3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryMapInfo {
    pub region_count: u64,
    pub regions: [MemoryRegion; MAX_MEMORY_REGIONS],
}

impl MemoryMapInfo {
    pub const fn empty() -> Self {
        Self {
            region_count: 0,
            regions: [MemoryRegion::empty(); MAX_MEMORY_REGIONS],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryRegion {
    pub start: u64,
    pub size: u64,
    pub kind: MemoryRegionKind,
}

impl MemoryRegion {
    pub const fn empty() -> Self {
        Self {
            start: 0,
            size: 0,
            kind: MemoryRegionKind::Reserved,
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryRegionKind {
    Usable = 0,
    Bootloader = 1,
    Kernel = 2,
    Framebuffer = 3,
    Acpi = 4,
    Mmio = 5,
    Reserved = 6,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InitrdInfo {
    pub base: u64,
    pub size: u64,
}
