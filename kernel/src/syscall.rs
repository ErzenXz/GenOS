pub use genos_abi::{
    USER_ABI_VERSION, USER_PING_REPLY as PING_REPLY,
    USER_SYSCALL_ABI_VERSION as SYSCALL_ABI_VERSION,
    USER_SYSCALL_CHECK_COMPATIBILITY as SYSCALL_CHECK_COMPATIBILITY,
    USER_SYSCALL_CLOSE_ENDPOINT as SYSCALL_CLOSE_ENDPOINT,
    USER_SYSCALL_CLOSE_HANDLE as SYSCALL_CLOSE_HANDLE,
    USER_SYSCALL_CONNECT_ENDPOINT as SYSCALL_CONNECT_ENDPOINT,
    USER_SYSCALL_CONSOLE_CLEAR as SYSCALL_CONSOLE_CLEAR,
    USER_SYSCALL_CONSOLE_SET_INPUT as SYSCALL_CONSOLE_SET_INPUT,
    USER_SYSCALL_CONSOLE_WRITE as SYSCALL_CONSOLE_WRITE,
    USER_SYSCALL_CREATE_DIRECTORY as SYSCALL_CREATE_DIRECTORY,
    USER_SYSCALL_CREATE_ENDPOINT as SYSCALL_CREATE_ENDPOINT,
    USER_SYSCALL_EXECUTABLE_OPEN as SYSCALL_EXECUTABLE_OPEN, USER_SYSCALL_EXIT as SYSCALL_EXIT,
    USER_SYSCALL_HEAP_MAP as SYSCALL_HEAP_MAP, USER_SYSCALL_HEAP_UNMAP as SYSCALL_HEAP_UNMAP,
    USER_SYSCALL_NATIVE_SPAWN as SYSCALL_NATIVE_SPAWN,
    USER_SYSCALL_NETWORK_CONFIG as SYSCALL_NETWORK_CONFIG,
    USER_SYSCALL_OPEN_FILE as SYSCALL_OPEN_FILE,
    USER_SYSCALL_OPEN_FILE_WITH_RIGHTS as SYSCALL_OPEN_FILE_WITH_RIGHTS,
    USER_SYSCALL_PING as SYSCALL_PING, USER_SYSCALL_PROCESS_KILL as SYSCALL_PROCESS_KILL,
    USER_SYSCALL_PROCESS_LAUNCH as SYSCALL_PROCESS_LAUNCH,
    USER_SYSCALL_PROCESS_REAP as SYSCALL_PROCESS_REAP,
    USER_SYSCALL_PROCESS_STATUS as SYSCALL_PROCESS_STATUS,
    USER_SYSCALL_READ_DIRECTORY as SYSCALL_READ_DIRECTORY,
    USER_SYSCALL_READ_FILE as SYSCALL_READ_FILE, USER_SYSCALL_READ_HANDLE as SYSCALL_READ_HANDLE,
    USER_SYSCALL_RECEIVE as SYSCALL_RECEIVE,
    USER_SYSCALL_RECEIVE_ENDPOINT as SYSCALL_RECEIVE_ENDPOINT,
    USER_SYSCALL_REMOVE_PATH as SYSCALL_REMOVE_PATH, USER_SYSCALL_REPORT as SYSCALL_REPORT,
    USER_SYSCALL_SEND as SYSCALL_SEND, USER_SYSCALL_SEND_ENDPOINT as SYSCALL_SEND_ENDPOINT,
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
    USER_SYSCALL_STREAM_CANCEL as SYSCALL_STREAM_CANCEL,
    USER_SYSCALL_STREAM_CREATE as SYSCALL_STREAM_CREATE,
    USER_SYSCALL_STREAM_GRANT as SYSCALL_STREAM_GRANT,
    USER_SYSCALL_STREAM_READ as SYSCALL_STREAM_READ,
    USER_SYSCALL_STREAM_WAIT as SYSCALL_STREAM_WAIT,
    USER_SYSCALL_STREAM_WRITE as SYSCALL_STREAM_WRITE,
    USER_SYSCALL_SYSTEM_INFO as SYSCALL_SYSTEM_INFO,
    USER_SYSCALL_TCP_EXCHANGE as SYSCALL_TCP_EXCHANGE,
    USER_SYSCALL_TRUNCATE_HANDLE as SYSCALL_TRUNCATE_HANDLE,
    USER_SYSCALL_UDP_EXCHANGE as SYSCALL_UDP_EXCHANGE,
    USER_SYSCALL_WAIT_CHILD as SYSCALL_WAIT_CHILD, USER_SYSCALL_WAIT_INPUT as SYSCALL_WAIT_INPUT,
    USER_SYSCALL_WORKING_DIRECTORY as SYSCALL_WORKING_DIRECTORY,
    USER_SYSCALL_WRITE as SYSCALL_WRITE, USER_SYSCALL_WRITE_HANDLE as SYSCALL_WRITE_HANDLE,
    USER_SYSCALL_YIELD as SYSCALL_YIELD,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PowerAction {
    Shutdown,
    Reboot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyscallAction {
    Power {
        supervisor: u64,
        action: PowerAction,
    },
    SpawnGranted {
        supervisor: u64,
        address: u64,
        file: u64,
        writable: bool,
    },
    SpawnExplicit {
        supervisor: u64,
        address: u64,
        length: u64,
    },
    FileTool {
        operation: u64,
        source_address: u64,
        source_length: u64,
        argument_address: u64,
        argument_length: u64,
        line: u64,
    },
    Return(u64),
    DnsId,
    Uptime,
    StreamCreate {
        address: u64,
        length: u64,
    },
    StreamRead {
        handle: u64,
        address: u64,
        capacity: u64,
    },
    StreamWrite {
        handle: u64,
        address: u64,
        length: u64,
    },
    StreamWait {
        handle: u64,
        timeout_ticks: u64,
    },
    StreamCancel {
        process_handle: u64,
    },
    StreamGrant {
        process_handle: u64,
        handle: u64,
    },
    HeapMap {
        pages: u64,
    },
    HeapUnmap {
        address: u64,
        pages: u64,
    },
    Exit(u8),
    Yield,
    Report {
        address: u64,
        length: u64,
    },
    Write {
        address: u64,
        length: u64,
    },
    Sleep {
        ticks: u64,
    },
    /// Legacy direct-PID send, unreachable from ABI 9 onwards.
    Send {
        pid: u8,
        value: u64,
    },
    /// Legacy inbox receive, unreachable from ABI 9 onwards.
    Receive,
    WaitChild {
        pid: u8,
    },
    SystemInfo {
        address: u64,
        length: u64,
    },
    ReadFile {
        path_address: u64,
        path_length: u64,
        output_address: u64,
        output_capacity: u64,
    },
    OpenFile {
        path_address: u64,
        path_length: u64,
    },
    ReadHandle {
        handle: u64,
        output_address: u64,
        output_capacity: u64,
    },
    StatHandle {
        handle: u64,
        output_address: u64,
        output_length: u64,
    },
    CloseHandle {
        handle: u64,
    },
    OpenFileWithRights {
        path_address: u64,
        path_length: u64,
        rights: u64,
    },
    WriteHandle {
        handle: u64,
        input_address: u64,
        input_length: u64,
    },
    TruncateHandle {
        handle: u64,
    },
    WaitInput {
        output_address: u64,
        output_length: u64,
        mask: u64,
        timed: bool,
    },
    CreateEndpoint,
    ConnectEndpoint {
        pid: u8,
    },
    SendEndpoint {
        handle: u64,
        value: u64,
    },
    ReceiveEndpoint {
        handle: u64,
        output_address: u64,
        output_length: u64,
    },
    CloseEndpoint {
        handle: u64,
    },
    ConsoleWrite {
        handle: u64,
        address: u64,
        length: u64,
        kind: u64,
    },
    ConsoleSetInput {
        handle: u64,
        address: u64,
        length: u64,
    },
    ConsoleClear {
        handle: u64,
    },
    ConsoleMode {
        handle: u64,
        operation: u64,
        mode: u64,
    },
    ConsoleInterrupt {
        handle: u64,
        operation: u64,
    },
    SetWorkingDirectory {
        handle: u64,
    },
    WorkingDirectory {
        output_address: u64,
        output_capacity: u64,
    },
    ReadDirectory {
        handle: u64,
        cursor: u64,
        output_address: u64,
        output_length: u64,
    },
    ExecutableOpen {
        name_address: u64,
        name_length: u64,
    },
    PipelineSpawn {
        supervisor: u64,
        executable: u64,
        argument_address: u64,
        argument_length: u64,
        reader: u64,
        writer: u64,
    },
    NativeSpawn {
        supervisor: u64,
        executable: u64,
        argument_address: u64,
        argument_length: u64,
    },
    ProcessQuota {
        supervisor: u64,
        operation: u64,
        limit: u64,
    },
    ProcessLaunch {
        supervisor: u64,
        image: u64,
        mode: u64,
    },
    ProcessStatus {
        handle: u64,
        output_address: u64,
        output_length: u64,
    },
    ProcessPause {
        handle: u64,
        paused: bool,
    },
    ProcessKill {
        handle: u64,
    },
    ProcessReap {
        handle: u64,
        output_address: u64,
        output_length: u64,
    },
    CreateDirectory {
        parent: u64,
        name_address: u64,
        name_length: u64,
    },
    RemovePath {
        parent: u64,
        name_address: u64,
        name_length: u64,
    },
    NetworkConfig {
        output_address: u64,
        output_length: u64,
    },
    UdpExchange {
        target: u32,
        port: u16,
        input_address: u64,
        input_length: u64,
        output_address: u64,
        output_capacity: u64,
    },
    TcpExchange {
        target: u32,
        port: u16,
        input_address: u64,
        input_length: u64,
        output_address: u64,
        output_capacity: u64,
    },
    SocketOpen {
        protocol: u64,
    },
    SocketConnect {
        handle: u64,
        target: u32,
        port: u16,
    },
    SocketConnect6 {
        handle: u64,
        target: [u8; 16],
        port: u16,
    },
    SocketBind {
        handle: u64,
        port: u16,
    },
    SocketListen {
        handle: u64,
        backlog: u64,
    },
    SocketAccept {
        handle: u64,
    },
    SocketSend {
        handle: u64,
        input_address: u64,
        input_length: u64,
    },
    SocketReceive {
        handle: u64,
        output_address: u64,
        output_capacity: u64,
    },
    SocketStatus {
        handle: u64,
        output_address: u64,
        output_length: u64,
    },
    SocketWait {
        handle: u64,
        readiness: u64,
        timeout_ticks: u64,
    },
    SocketShutdown {
        handle: u64,
        direction: u64,
    },
    SocketClose {
        handle: u64,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyscallError {
    UnknownNumber,
    InvalidArgument,
    Unavailable,
    UnsupportedVersion,
}

const CONSOLE_HANDLE_TAG: u64 = 0xc1 << 56;
const LIFECYCLE_HANDLE_TAG: u64 = 0xc2 << 56;

pub const fn console_handle(pid: u8, generation: u64) -> u64 {
    CONSOLE_HANDLE_TAG | ((pid as u64) << 48) | (generation & 0x0000_ffff_ffff_ffff)
}

pub const fn console_capability_valid(owned: u64, presented: u64) -> bool {
    owned != 0 && owned == presented && presented & (0xff << 56) == CONSOLE_HANDLE_TAG
}

pub const fn lifecycle_handle(generation: u64) -> u64 {
    LIFECYCLE_HANDLE_TAG | (generation & 0x00ff_ffff_ffff_ffff)
}

pub const fn lifecycle_capability_valid(owned: u64, presented: u64) -> bool {
    owned != 0 && owned == presented && presented & (0xff << 56) == LIFECYCLE_HANDLE_TAG
}

pub fn dispatch(number: u64, args: [u64; 6]) -> Result<SyscallAction, SyscallError> {
    match number {
        genos_abi::USER_SYSCALL_DNS_ID if args == [0; 6] => Ok(SyscallAction::DnsId),
        genos_abi::USER_SYSCALL_UPTIME if args == [0; 6] => Ok(SyscallAction::Uptime),
        SYSCALL_PING if args == [0; 6] => Ok(SyscallAction::Return(PING_REPLY)),
        SYSCALL_ABI_VERSION if args == [0; 6] => Ok(SyscallAction::Return(USER_ABI_VERSION)),
        SYSCALL_CHECK_COMPATIBILITY if args[3..] == [0; 3] => {
            if args[0] != USER_ABI_VERSION
                || args[1] != genos_abi::USER_IMAGE_LAYOUT_VERSION
                || args[2] & !genos_abi::USER_FEATURES != 0
            {
                Err(SyscallError::UnsupportedVersion)
            } else {
                Ok(SyscallAction::Return(0))
            }
        }
        SYSCALL_STREAM_CREATE
            if args[0] != 0
                && args[1] == core::mem::size_of::<genos_abi::UserStreamPair>() as u64
                && args[0].checked_add(args[1]).is_some()
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::StreamCreate {
                address: args[0],
                length: args[1],
            })
        }
        SYSCALL_STREAM_READ | SYSCALL_STREAM_WRITE
            if args[0] != 0
                && args[2] <= genos_abi::USER_STREAM_IO_MAX as u64
                && (args[2] == 0 || args[1] != 0)
                && args[1].checked_add(args[2]).is_some()
                && args[3..] == [0; 3] =>
        {
            if number == SYSCALL_STREAM_READ {
                Ok(SyscallAction::StreamRead {
                    handle: args[0],
                    address: args[1],
                    capacity: args[2],
                })
            } else {
                Ok(SyscallAction::StreamWrite {
                    handle: args[0],
                    address: args[1],
                    length: args[2],
                })
            }
        }
        SYSCALL_STREAM_WAIT
            if args[0] != 0
                && args[1] <= genos_abi::USER_STREAM_WAIT_MAX_TICKS
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::StreamWait {
                handle: args[0],
                timeout_ticks: args[1],
            })
        }
        SYSCALL_STREAM_GRANT if args[0] != 0 && args[1] != 0 && args[2..] == [0; 4] => {
            Ok(SyscallAction::StreamGrant {
                process_handle: args[0],
                handle: args[1],
            })
        }
        SYSCALL_STREAM_CANCEL if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::StreamCancel {
                process_handle: args[0],
            })
        }
        SYSCALL_HEAP_MAP
            if (1..=genos_abi::USER_HEAP_PAGE_CAPACITY).contains(&args[0])
                && args[1..] == [0; 5] =>
        {
            Ok(SyscallAction::HeapMap { pages: args[0] })
        }
        SYSCALL_HEAP_UNMAP
            if args[0] != 0
                && (1..=genos_abi::USER_HEAP_PAGE_CAPACITY).contains(&args[1])
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::HeapUnmap {
                address: args[0],
                pages: args[1],
            })
        }
        SYSCALL_EXIT if args[0] <= u8::MAX as u64 && args[1..] == [0; 5] => {
            Ok(SyscallAction::Exit(args[0] as u8))
        }
        SYSCALL_YIELD if args == [0; 6] => Ok(SyscallAction::Yield),
        SYSCALL_REPORT if args[0] != 0 && args[1] == 8 && args[2..] == [0; 4] => {
            Ok(SyscallAction::Report {
                address: args[0],
                length: args[1],
            })
        }
        SYSCALL_WRITE if args[0] != 0 && (1..=80).contains(&args[1]) && args[2..] == [0; 4] => {
            Ok(SyscallAction::Write {
                address: args[0],
                length: args[1],
            })
        }
        SYSCALL_SLEEP if (1..=10_000).contains(&args[0]) && args[1..] == [0; 5] => {
            Ok(SyscallAction::Sleep { ticks: args[0] })
        }
        SYSCALL_WAIT_CHILD if (1..=u8::MAX as u64).contains(&args[0]) && args[1..] == [0; 5] => {
            Ok(SyscallAction::WaitChild { pid: args[0] as u8 })
        }
        SYSCALL_SYSTEM_INFO
            if args[0] != 0
                && args[1] == core::mem::size_of::<genos_abi::UserSystemInfo>() as u64
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::SystemInfo {
                address: args[0],
                length: args[1],
            })
        }
        SYSCALL_READ_FILE
            if args[0] != 0
                && (1..=64).contains(&args[1])
                && args[2] != 0
                && (1..=genos_abi::USER_FILE_READ_MAX as u64).contains(&args[3])
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::ReadFile {
                path_address: args[0],
                path_length: args[1],
                output_address: args[2],
                output_capacity: args[3],
            })
        }
        SYSCALL_OPEN_FILE if args[0] != 0 && (1..=64).contains(&args[1]) && args[2..] == [0; 4] => {
            Ok(SyscallAction::OpenFile {
                path_address: args[0],
                path_length: args[1],
            })
        }
        SYSCALL_READ_HANDLE
            if args[0] != 0
                && (args[2] == 0 || args[1] != 0)
                && args[2] <= genos_abi::USER_FILE_READ_MAX as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ReadHandle {
                handle: args[0],
                output_address: args[1],
                output_capacity: args[2],
            })
        }
        SYSCALL_STAT_HANDLE
            if args[0] != 0
                && args[1] != 0
                && args[2] == core::mem::size_of::<genos_abi::UserFileStat>() as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::StatHandle {
                handle: args[0],
                output_address: args[1],
                output_length: args[2],
            })
        }
        SYSCALL_CLOSE_HANDLE if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::CloseHandle { handle: args[0] })
        }
        SYSCALL_OPEN_FILE_WITH_RIGHTS
            if args[0] != 0
                && (1..=64).contains(&args[1])
                && args[2] != 0
                && args[2] & !genos_abi::USER_FILE_RIGHTS_MASK == 0
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::OpenFileWithRights {
                path_address: args[0],
                path_length: args[1],
                rights: args[2],
            })
        }
        SYSCALL_WRITE_HANDLE
            if args[0] != 0
                && (args[2] == 0 || args[1] != 0)
                && args[2] <= genos_abi::USER_FILE_WRITE_MAX as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::WriteHandle {
                handle: args[0],
                input_address: args[1],
                input_length: args[2],
            })
        }
        SYSCALL_WAIT_INPUT
            if args[0] != 0
                && args[1] == core::mem::size_of::<genos_abi::UserInputEvent>() as u64
                && args[2] != 0
                && args[2] & !genos_abi::USER_INPUT_MASK_ALL == 0
                && args[3] <= 1
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::WaitInput {
                output_address: args[0],
                output_length: args[1],
                mask: args[2],
                timed: args[3] == 1,
            })
        }
        SYSCALL_CREATE_ENDPOINT if args == [0; 6] => Ok(SyscallAction::CreateEndpoint),
        SYSCALL_CONNECT_ENDPOINT
            if (1..=u8::MAX as u64).contains(&args[0]) && args[1..] == [0; 5] =>
        {
            Ok(SyscallAction::ConnectEndpoint { pid: args[0] as u8 })
        }
        SYSCALL_SEND_ENDPOINT if args[0] != 0 && args[2..] == [0; 4] => {
            Ok(SyscallAction::SendEndpoint {
                handle: args[0],
                value: args[1],
            })
        }
        SYSCALL_RECEIVE_ENDPOINT
            if args[0] != 0
                && args[1] != 0
                && args[2] == core::mem::size_of::<genos_abi::UserChannelMessage>() as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ReceiveEndpoint {
                handle: args[0],
                output_address: args[1],
                output_length: args[2],
            })
        }
        SYSCALL_CLOSE_ENDPOINT if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::CloseEndpoint { handle: args[0] })
        }
        SYSCALL_CONSOLE_WRITE
            if args[0] != 0
                && args[1] != 0
                && (1..=genos_abi::USER_CONSOLE_TEXT_MAX as u64).contains(&args[2])
                && args[3] <= genos_abi::USER_CONSOLE_LINE_STATUS
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::ConsoleWrite {
                handle: args[0],
                address: args[1],
                length: args[2],
                kind: args[3],
            })
        }
        SYSCALL_CONSOLE_SET_INPUT
            if args[0] != 0
                && args[2] <= genos_abi::USER_CONSOLE_TEXT_MAX as u64
                && (args[2] == 0 || args[1] != 0)
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ConsoleSetInput {
                handle: args[0],
                address: args[1],
                length: args[2],
            })
        }
        genos_abi::USER_SYSCALL_CONSOLE_MODE
            if args[0] != 0
                && ((args[1] == genos_abi::USER_CONSOLE_MODE_GET && args[2] == 0)
                    || (args[1] == genos_abi::USER_CONSOLE_MODE_SET && args[2] & !3 == 0)
                    || (args[1] == genos_abi::USER_CONSOLE_MODE_DELEGATE && args[2] != 0))
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ConsoleMode {
                handle: args[0],
                operation: args[1],
                mode: args[2],
            })
        }
        genos_abi::USER_SYSCALL_CONSOLE_INTERRUPT
            if args[0] != 0
                && args[1] <= genos_abi::USER_CONSOLE_INTERRUPT_DISARM
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::ConsoleInterrupt {
                handle: args[0],
                operation: args[1],
            })
        }
        genos_abi::USER_SYSCALL_POWER if args[0] != 0 && args[2..] == [0; 4] => {
            let action = match args[1] {
                genos_abi::USER_POWER_SHUTDOWN => PowerAction::Shutdown,
                genos_abi::USER_POWER_REBOOT => PowerAction::Reboot,
                _ => return Err(SyscallError::InvalidArgument),
            };
            Ok(SyscallAction::Power {
                supervisor: args[0],
                action,
            })
        }
        SYSCALL_CONSOLE_CLEAR if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::ConsoleClear { handle: args[0] })
        }
        SYSCALL_SET_WORKING_DIRECTORY if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::SetWorkingDirectory { handle: args[0] })
        }
        SYSCALL_WORKING_DIRECTORY
            if args[0] != 0
                && (1..=genos_abi::USER_PATH_MAX as u64).contains(&args[1])
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::WorkingDirectory {
                output_address: args[0],
                output_capacity: args[1],
            })
        }
        SYSCALL_READ_DIRECTORY
            if args[0] != 0
                && args[2] != 0
                && args[3] == core::mem::size_of::<genos_abi::UserDirectoryEntry>() as u64
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::ReadDirectory {
                handle: args[0],
                cursor: args[1],
                output_address: args[2],
                output_length: args[3],
            })
        }
        SYSCALL_TRUNCATE_HANDLE if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::TruncateHandle { handle: args[0] })
        }
        SYSCALL_EXECUTABLE_OPEN
            if args[0] != 0 && (1..=16).contains(&args[1]) && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::ExecutableOpen {
                name_address: args[0],
                name_length: args[1],
            })
        }
        genos_abi::USER_SYSCALL_SPAWN_GRANTED
            if args[0] != 0
                && args[1] != 0
                && args[2] == genos_abi::native_spawn::SIZE as u64
                && (args[3] != 0 || args[4] == 1)
                && args[4] <= 1
                && args[5] == 0 =>
        {
            Ok(SyscallAction::SpawnGranted {
                supervisor: args[0],
                address: args[1],
                file: args[3],
                writable: args[4] == 1,
            })
        }
        genos_abi::USER_SYSCALL_SPAWN_EXPLICIT
            if args[0] != 0
                && args[1] != 0
                && args[2] == genos_abi::native_spawn::SIZE as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SpawnExplicit {
                supervisor: args[0],
                address: args[1],
                length: args[2],
            })
        }
        genos_abi::USER_SYSCALL_PIPELINE_SPAWN
            if args[..3].iter().all(|value| *value != 0)
                && (1..=genos_abi::USER_PATH_MAX as u64).contains(&args[3])
                && args[4] != 0
                && args[5] != 0
                && args[4] != args[5] =>
        {
            Ok(SyscallAction::PipelineSpawn {
                supervisor: args[0],
                executable: args[1],
                argument_address: args[2],
                argument_length: args[3],
                reader: args[4],
                writer: args[5],
            })
        }
        SYSCALL_NATIVE_SPAWN
            if args[0] != 0
                && args[1] != 0
                && args[2] != 0
                && (1..=genos_abi::USER_PATH_MAX as u64).contains(&args[3])
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::NativeSpawn {
                supervisor: args[0],
                executable: args[1],
                argument_address: args[2],
                argument_length: args[3],
            })
        }
        genos_abi::USER_SYSCALL_PROCESS_QUOTA
            if args[0] != 0
                && ((args[1] == genos_abi::USER_PROCESS_QUOTA_GET && args[2] == 0)
                    || (args[1] == genos_abi::USER_PROCESS_QUOTA_SET
                        && args[2] <= genos_abi::USER_PROCESS_HANDLE_CAPACITY))
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ProcessQuota {
                supervisor: args[0],
                operation: args[1],
                limit: args[2],
            })
        }
        SYSCALL_PROCESS_LAUNCH
            if args[0] != 0
                && args[1] == genos_abi::USER_PROCESS_IMAGE_INIT
                && matches!(
                    args[2],
                    genos_abi::USER_PROCESS_MODE_NORMAL | genos_abi::USER_PROCESS_MODE_HOLD
                )
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ProcessLaunch {
                supervisor: args[0],
                image: args[1],
                mode: args[2],
            })
        }
        SYSCALL_PROCESS_STATUS
            if args[0] != 0
                && args[1] != 0
                && args[2] == core::mem::size_of::<genos_abi::UserProcessStatus>() as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ProcessStatus {
                handle: args[0],
                output_address: args[1],
                output_length: args[2],
            })
        }
        genos_abi::USER_SYSCALL_PROCESS_PAUSE
            if args[0] != 0 && args[1] <= 1 && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::ProcessPause {
                handle: args[0],
                paused: args[1] == 1,
            })
        }
        SYSCALL_PROCESS_KILL if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::ProcessKill { handle: args[0] })
        }
        SYSCALL_PROCESS_REAP
            if args[0] != 0
                && args[1] != 0
                && args[2] == core::mem::size_of::<genos_abi::UserProcessStatus>() as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::ProcessReap {
                handle: args[0],
                output_address: args[1],
                output_length: args[2],
            })
        }
        genos_abi::USER_SYSCALL_FILE_TOOL
            if args[0] <= genos_abi::USER_FILE_TOOL_DELETE
                && args[1] != 0
                && (1..=genos_abi::USER_PATH_MAX as u64).contains(&args[2])
                && (args[4] == 0 || args[3] != 0)
                && args[4] <= genos_abi::USER_CONSOLE_TEXT_MAX as u64 =>
        {
            Ok(SyscallAction::FileTool {
                operation: args[0],
                source_address: args[1],
                source_length: args[2],
                argument_address: args[3],
                argument_length: args[4],
                line: args[5],
            })
        }
        SYSCALL_CREATE_DIRECTORY
            if args[0] != 0
                && args[1] != 0
                && (1..=genos_abi::USER_DIRECTORY_NAME_MAX as u64).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::CreateDirectory {
                parent: args[0],
                name_address: args[1],
                name_length: args[2],
            })
        }
        SYSCALL_REMOVE_PATH
            if args[0] != 0
                && args[1] != 0
                && (1..=genos_abi::USER_DIRECTORY_NAME_MAX as u64).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::RemovePath {
                parent: args[0],
                name_address: args[1],
                name_length: args[2],
            })
        }
        SYSCALL_NETWORK_CONFIG
            if args[0] != 0
                && args[1] == core::mem::size_of::<genos_abi::UserNetworkConfig>() as u64
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::NetworkConfig {
                output_address: args[0],
                output_length: args[1],
            })
        }
        SYSCALL_UDP_EXCHANGE | SYSCALL_TCP_EXCHANGE
            if args[0] <= u32::MAX as u64
                && (1..=u16::MAX as u64).contains(&args[1])
                && args[2] != 0
                && (1..=genos_abi::USER_FILE_WRITE_MAX as u64).contains(&args[3])
                && args[4] != 0
                && (1..=genos_abi::USER_FILE_READ_MAX as u64).contains(&args[5]) =>
        {
            let action = if number == SYSCALL_UDP_EXCHANGE {
                SyscallAction::UdpExchange {
                    target: args[0] as u32,
                    port: args[1] as u16,
                    input_address: args[2],
                    input_length: args[3],
                    output_address: args[4],
                    output_capacity: args[5],
                }
            } else {
                SyscallAction::TcpExchange {
                    target: args[0] as u32,
                    port: args[1] as u16,
                    input_address: args[2],
                    input_length: args[3],
                    output_address: args[4],
                    output_capacity: args[5],
                }
            };
            Ok(action)
        }
        SYSCALL_SOCKET_OPEN
            if matches!(
                args[0],
                genos_abi::USER_SOCKET_PROTOCOL_UDP
                    | genos_abi::USER_SOCKET_PROTOCOL_UDP6
                    | genos_abi::USER_SOCKET_PROTOCOL_TCP_STREAM
                    | genos_abi::USER_SOCKET_PROTOCOL_ICMP_ECHO
            ) && args[1..] == [0; 5] =>
        {
            Ok(SyscallAction::SocketOpen { protocol: args[0] })
        }
        SYSCALL_SOCKET_CONNECT
            if args[0] != 0
                && args[1] <= u32::MAX as u64
                && args[1] != 0
                && (1..=u16::MAX as u64).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SocketConnect {
                handle: args[0],
                target: args[1] as u32,
                port: args[2] as u16,
            })
        }
        genos_abi::USER_SYSCALL_SOCKET_CONNECT6
            if args[0] != 0
                && ((args[1] | args[2]) != 0 || args[3] == 53)
                && (1..=u16::MAX as u64).contains(&args[3])
                && args[4..] == [0; 2] =>
        {
            Ok(SyscallAction::SocketConnect6 {
                handle: args[0],
                target: ((u128::from(args[1]) << 64) | u128::from(args[2])).to_be_bytes(),
                port: args[3] as u16,
            })
        }
        SYSCALL_SOCKET_BIND
            if args[0] != 0
                && (genos_abi::USER_SOCKET_LISTENER_PORT_MIN..=u16::MAX as u64)
                    .contains(&args[1])
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::SocketBind {
                handle: args[0],
                port: args[1] as u16,
            })
        }
        SYSCALL_SOCKET_LISTEN
            if args[0] != 0
                && (1..=genos_abi::USER_SOCKET_LISTENER_BACKLOG_CAPACITY).contains(&args[1])
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::SocketListen {
                handle: args[0],
                backlog: args[1],
            })
        }
        SYSCALL_SOCKET_ACCEPT if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::SocketAccept { handle: args[0] })
        }
        SYSCALL_SOCKET_SEND
            if args[0] != 0
                && args[1] != 0
                && (1..=genos_abi::USER_SOCKET_BUFFER_CAPACITY).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SocketSend {
                handle: args[0],
                input_address: args[1],
                input_length: args[2],
            })
        }
        SYSCALL_SOCKET_RECEIVE
            if args[0] != 0
                && args[1] != 0
                && (1..=genos_abi::USER_SOCKET_BUFFER_CAPACITY).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SocketReceive {
                handle: args[0],
                output_address: args[1],
                output_capacity: args[2],
            })
        }
        SYSCALL_SOCKET_STATUS
            if args[0] != 0
                && args[1] != 0
                && args[2] == core::mem::size_of::<genos_abi::UserSocketStatus>() as u64
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SocketStatus {
                handle: args[0],
                output_address: args[1],
                output_length: args[2],
            })
        }
        SYSCALL_SOCKET_WAIT
            if args[0] != 0
                && args[1] != 0
                && args[1] & !genos_abi::USER_SOCKET_READY_MASK == 0
                && (1..=genos_abi::USER_SOCKET_WAIT_MAX_TICKS).contains(&args[2])
                && args[3..] == [0; 3] =>
        {
            Ok(SyscallAction::SocketWait {
                handle: args[0],
                readiness: args[1],
                timeout_ticks: args[2],
            })
        }
        SYSCALL_SOCKET_SHUTDOWN
            if args[0] != 0
                && matches!(
                    args[1],
                    genos_abi::USER_SOCKET_SHUTDOWN_READ
                        | genos_abi::USER_SOCKET_SHUTDOWN_WRITE
                        | genos_abi::USER_SOCKET_SHUTDOWN_BOTH
                )
                && args[2..] == [0; 4] =>
        {
            Ok(SyscallAction::SocketShutdown {
                handle: args[0],
                direction: args[1],
            })
        }
        SYSCALL_SOCKET_CLOSE if args[0] != 0 && args[1..] == [0; 5] => {
            Ok(SyscallAction::SocketClose { handle: args[0] })
        }
        SYSCALL_PING
        | genos_abi::USER_SYSCALL_DNS_ID
        | genos_abi::USER_SYSCALL_UPTIME
        | genos_abi::USER_SYSCALL_PROCESS_PAUSE
        | genos_abi::USER_SYSCALL_FILE_TOOL
        | genos_abi::USER_SYSCALL_SPAWN_GRANTED
        | genos_abi::USER_SYSCALL_SPAWN_EXPLICIT
        | SYSCALL_CHECK_COMPATIBILITY
        | SYSCALL_STREAM_CREATE
        | SYSCALL_STREAM_READ
        | SYSCALL_STREAM_WRITE
        | SYSCALL_STREAM_WAIT
        | SYSCALL_STREAM_CANCEL
        | SYSCALL_STREAM_GRANT
        | SYSCALL_HEAP_MAP
        | SYSCALL_HEAP_UNMAP
        | SYSCALL_EXECUTABLE_OPEN
        | SYSCALL_NATIVE_SPAWN
        | genos_abi::USER_SYSCALL_PIPELINE_SPAWN
        | genos_abi::USER_SYSCALL_CONSOLE_MODE
        | genos_abi::USER_SYSCALL_CONSOLE_INTERRUPT
        | SYSCALL_ABI_VERSION
        | SYSCALL_EXIT
        | SYSCALL_YIELD
        | SYSCALL_REPORT
        | SYSCALL_WRITE
        | SYSCALL_SLEEP
        | SYSCALL_WAIT_CHILD
        | SYSCALL_SYSTEM_INFO
        | SYSCALL_READ_FILE
        | SYSCALL_OPEN_FILE
        | SYSCALL_READ_HANDLE
        | SYSCALL_STAT_HANDLE
        | SYSCALL_CLOSE_HANDLE
        | SYSCALL_OPEN_FILE_WITH_RIGHTS
        | SYSCALL_WRITE_HANDLE
        | SYSCALL_WAIT_INPUT
        | SYSCALL_CREATE_ENDPOINT
        | SYSCALL_CONNECT_ENDPOINT
        | SYSCALL_SEND_ENDPOINT
        | SYSCALL_RECEIVE_ENDPOINT
        | SYSCALL_CLOSE_ENDPOINT
        | SYSCALL_CONSOLE_WRITE
        | SYSCALL_CONSOLE_SET_INPUT
        | SYSCALL_CONSOLE_CLEAR
        | genos_abi::USER_SYSCALL_POWER
        | SYSCALL_READ_DIRECTORY
        | SYSCALL_TRUNCATE_HANDLE
        | genos_abi::USER_SYSCALL_PROCESS_QUOTA
        | SYSCALL_PROCESS_LAUNCH
        | SYSCALL_PROCESS_STATUS
        | SYSCALL_PROCESS_KILL
        | SYSCALL_PROCESS_REAP
        | SYSCALL_CREATE_DIRECTORY
        | SYSCALL_REMOVE_PATH
        | SYSCALL_NETWORK_CONFIG
        | SYSCALL_UDP_EXCHANGE
        | SYSCALL_TCP_EXCHANGE
        | SYSCALL_SOCKET_OPEN
        | genos_abi::USER_SYSCALL_SOCKET_CONNECT6
        | SYSCALL_SOCKET_CONNECT
        | SYSCALL_SOCKET_BIND
        | SYSCALL_SOCKET_LISTEN
        | SYSCALL_SOCKET_ACCEPT
        | SYSCALL_SOCKET_SEND
        | SYSCALL_SOCKET_RECEIVE
        | SYSCALL_SOCKET_STATUS
        | SYSCALL_SOCKET_WAIT
        | SYSCALL_SOCKET_SHUTDOWN
        | SYSCALL_SET_WORKING_DIRECTORY
        | SYSCALL_WORKING_DIRECTORY
        | SYSCALL_SOCKET_CLOSE => Err(SyscallError::InvalidArgument),
        // `SYSCALL_SEND` and `SYSCALL_RECEIVE` stay reserved but unimplemented.
        _ => Err(SyscallError::UnknownNumber),
    }
}

/// Reply for a call outside the caller's launch profile. The decoder has no side
/// effects, so asking it which numbers exist grants nothing and needs no second
/// call list. Ordinary programs can still tell a call this kernel lacks from one
/// they may not use; sealed profiles get one uniform denial for every number.
#[inline(never)]
pub fn denied_code(profile: crate::sandbox::Profile, number: u64, args: [u64; 6]) -> u64 {
    use crate::sandbox::Profile;
    if !matches!(
        profile,
        Profile::EndpointService | Profile::ScopedReader | Profile::ScopedWriter
    ) && matches!(dispatch(number, args), Err(SyscallError::UnknownNumber))
    {
        return error_code(SyscallError::UnknownNumber);
    }
    error_code(SyscallError::InvalidArgument)
}

pub const fn error_code(error: SyscallError) -> u64 {
    match error {
        SyscallError::UnknownNumber => genos_abi::USER_ERROR_UNKNOWN_SYSCALL,
        SyscallError::InvalidArgument => genos_abi::USER_ERROR_INVALID_ARGUMENT,
        SyscallError::Unavailable => genos_abi::USER_ERROR_UNAVAILABLE,
        SyscallError::UnsupportedVersion => genos_abi::USER_ERROR_UNSUPPORTED_VERSION,
    }
}

pub fn validate_user_buffer(address: u64, length: u64, range_start: u64, range_size: u64) -> bool {
    if length == 0 || address < range_start {
        return false;
    }
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    let Some(range_end) = range_start.checked_add(range_size) else {
        return false;
    };
    end <= range_end
}

#[cfg(test)]
mod tests {
    #[test]
    fn connect6_uses_two_exact_address_words_and_no_user_pointers() {
        let call = genos_abi::USER_SYSCALL_SOCKET_CONNECT6;
        assert!(dispatch(call, [7, 0, 0, 53, 0, 0]).is_ok());
        assert_eq!(
            dispatch(call, [7, 0, 0, 54, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        let args = [7, 0xfd01020304050607, 0x08090a0b0c0d0e0f, 53, 0, 0];
        assert_eq!(
            dispatch(call, args),
            Ok(SyscallAction::SocketConnect6 {
                handle: 7,
                target: [253, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
                port: 53
            })
        );
        for (index, value) in [(0, 0), (3, 0), (3, 65536), (4, 1), (5, 1)] {
            let mut bad = args;
            bad[index] = value;
            assert_eq!(dispatch(call, bad), Err(SyscallError::InvalidArgument));
        }
    }

    #[test]
    fn console_modes_require_optional_feature_and_bounded_scalar_shape() {
        use super::*;
        use genos_abi::*;
        for mode in 0..4 {
            assert_eq!(
                dispatch(
                    USER_SYSCALL_CONSOLE_MODE,
                    [1, USER_CONSOLE_MODE_SET, mode, 0, 0, 0]
                ),
                Ok(SyscallAction::ConsoleMode {
                    handle: 1,
                    operation: USER_CONSOLE_MODE_SET,
                    mode
                })
            );
        }
        assert_eq!(
            dispatch(USER_SYSCALL_CONSOLE_MODE, [1, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::ConsoleMode {
                handle: 1,
                operation: 0,
                mode: 0
            })
        );
        assert!(matches!(
            dispatch(
                USER_SYSCALL_CONSOLE_MODE,
                [1, USER_CONSOLE_MODE_DELEGATE, 9, 0, 0, 0]
            ),
            Ok(SyscallAction::ConsoleMode { mode: 9, .. })
        ));
        for args in [
            [1, 2, 9, 1, 0, 0],
            [1, 3, 9, 0, 0, 0],
            [0; 6],
            [1, 2, 0, 0, 0, 0],
            [1, 0, 1, 0, 0, 0],
            [1, 1, 4, 0, 0, 0],
            [1, 1, u64::MAX, 0, 0, 0],
            [1, 1, 0, 1, 0, 0],
            [1, 1, 0, 0, 1, 0],
            [1, 1, 0, 0, 0, 1],
        ] {
            assert_eq!(
                dispatch(USER_SYSCALL_CONSOLE_MODE, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    USER_IMAGE_LAYOUT_VERSION,
                    USER_FEATURE_CONSOLE_MODE,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
    }

    #[test]
    fn console_interrupt_requires_bounded_scalar_shape_and_optional_feature() {
        use super::*;
        use genos_abi::*;
        for operation in 0..=USER_CONSOLE_INTERRUPT_DISARM {
            assert_eq!(
                dispatch(USER_SYSCALL_CONSOLE_INTERRUPT, [1, operation, 0, 0, 0, 0]),
                Ok(SyscallAction::ConsoleInterrupt {
                    handle: 1,
                    operation
                })
            );
        }
        for args in [
            [0; 6],
            [1, 3, 0, 0, 0, 0],
            [1, u64::MAX, 0, 0, 0, 0],
            [1, 0, 1, 0, 0, 0],
            [1, 0, 0, 1, 0, 0],
            [1, 0, 0, 0, 1, 0],
            [1, 0, 0, 0, 0, 1],
        ] {
            assert_eq!(
                dispatch(USER_SYSCALL_CONSOLE_INTERRUPT, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    USER_IMAGE_LAYOUT_VERSION,
                    USER_FEATURE_CONSOLE_INTERRUPT,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
    }
    use super::*;

    #[test]
    fn power_request_validates_action_handle_and_reserved_arguments() {
        use genos_abi::{USER_POWER_REBOOT, USER_POWER_SHUTDOWN, USER_SYSCALL_POWER};
        for (raw, action) in [
            (USER_POWER_SHUTDOWN, PowerAction::Shutdown),
            (USER_POWER_REBOOT, PowerAction::Reboot),
        ] {
            assert_eq!(
                dispatch(USER_SYSCALL_POWER, [7, raw, 0, 0, 0, 0]),
                Ok(SyscallAction::Power {
                    supervisor: 7,
                    action
                })
            );
        }
        for raw in [2, 3, u64::MAX] {
            assert_eq!(
                dispatch(USER_SYSCALL_POWER, [7, raw, 0, 0, 0, 0]),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(USER_SYSCALL_POWER, [0; 6]),
            Err(SyscallError::InvalidArgument)
        );
        for reserved in 2..6 {
            let mut args = [7, USER_POWER_REBOOT, 0, 0, 0, 0];
            args[reserved] = 1;
            assert_eq!(
                dispatch(USER_SYSCALL_POWER, args),
                Err(SyscallError::InvalidArgument)
            );
        }
    }

    #[test]
    fn file_tool_syscall_bounds_copied_ranges_and_negotiates_its_feature() {
        use genos_abi::{USER_FEATURE_FILE_TOOLS, USER_SYSCALL_FILE_TOOL};
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    genos_abi::USER_IMAGE_LAYOUT_VERSION,
                    USER_FEATURE_FILE_TOOLS,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
        assert_eq!(
            dispatch(USER_SYSCALL_FILE_TOOL, [0, 0x1000, 64, 0x2000, 64, 0]),
            Ok(SyscallAction::FileTool {
                operation: 0,
                source_address: 0x1000,
                source_length: 64,
                argument_address: 0x2000,
                argument_length: 64,
                line: 0,
            })
        );
        for args in [
            [5, 1, 1, 2, 1, 0],
            [0, 0, 1, 2, 1, 0],
            [0, 1, 0, 2, 1, 0],
            [0, 1, 65, 2, 1, 0],
            [0, 1, 1, 0, 1, 0],
            [0, 1, 1, 2, 81, 0],
        ] {
            assert_eq!(
                dispatch(USER_SYSCALL_FILE_TOOL, args),
                Err(SyscallError::InvalidArgument)
            );
        }
    }

    #[test]
    fn stream_extension_validates_shape_and_feature_negotiation() {
        assert_eq!(
            dispatch(SYSCALL_STREAM_CREATE, [0x6000, 16, 0, 0, 0, 0]),
            Ok(SyscallAction::StreamCreate {
                address: 0x6000,
                length: 16
            })
        );
        assert_eq!(
            dispatch(SYSCALL_STREAM_READ, [7, 0x6000, 128, 0, 0, 0]),
            Ok(SyscallAction::StreamRead {
                handle: 7,
                address: 0x6000,
                capacity: 128
            })
        );
        assert_eq!(
            dispatch(SYSCALL_STREAM_WRITE, [7, 0x6000, 128, 0, 0, 0]),
            Ok(SyscallAction::StreamWrite {
                handle: 7,
                address: 0x6000,
                length: 128
            })
        );
        for call in [SYSCALL_STREAM_READ, SYSCALL_STREAM_WRITE] {
            assert!(dispatch(call, [7, 0, 0, 0, 0, 0]).is_ok());
            for args in [
                [0, 0x6000, 1, 0, 0, 0],
                [7, 0, 1, 0, 0, 0],
                [7, 0x6000, 129, 0, 0, 0],
                [7, u64::MAX, 1, 0, 0, 0],
            ] {
                assert_eq!(dispatch(call, args), Err(SyscallError::InvalidArgument));
            }
        }
        for timeout_ticks in [0, 1, genos_abi::USER_STREAM_WAIT_MAX_TICKS] {
            assert_eq!(
                dispatch(SYSCALL_STREAM_WAIT, [7, timeout_ticks, 0, 0, 0, 0]),
                Ok(SyscallAction::StreamWait {
                    handle: 7,
                    timeout_ticks
                })
            );
        }
        assert_eq!(
            dispatch(SYSCALL_STREAM_CANCEL, [9, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::StreamCancel { process_handle: 9 })
        );
        assert_eq!(
            dispatch(SYSCALL_STREAM_GRANT, [9, 7, 0, 0, 0, 0]),
            Ok(SyscallAction::StreamGrant {
                process_handle: 9,
                handle: 7
            })
        );
        for (call, valid, used) in [
            (SYSCALL_STREAM_CREATE, [0x6000, 16, 0, 0, 0, 0], 2),
            (SYSCALL_STREAM_READ, [7, 0x6000, 128, 0, 0, 0], 3),
            (SYSCALL_STREAM_WRITE, [7, 0x6000, 128, 0, 0, 0], 3),
            (SYSCALL_STREAM_WAIT, [7, 1, 0, 0, 0, 0], 2),
            (SYSCALL_STREAM_CANCEL, [9, 0, 0, 0, 0, 0], 1),
            (SYSCALL_STREAM_GRANT, [9, 7, 0, 0, 0, 0], 2),
        ] {
            for index in used..6 {
                let mut args = valid;
                args[index] = 1;
                assert_eq!(dispatch(call, args), Err(SyscallError::InvalidArgument));
            }
            assert_eq!(dispatch(call, [0; 6]), Err(SyscallError::InvalidArgument));
        }
        for args in [
            [0, 16, 0, 0, 0, 0],
            [0x6000, 15, 0, 0, 0, 0],
            [0x6000, 17, 0, 0, 0, 0],
            [u64::MAX - 8, 16, 0, 0, 0, 0],
        ] {
            assert_eq!(
                dispatch(SYSCALL_STREAM_CREATE, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(SYSCALL_STREAM_WAIT, [7, 10_001, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_STREAM_GRANT, [9, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    genos_abi::USER_IMAGE_LAYOUT_VERSION,
                    genos_abi::USER_FEATURE_STREAMS,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    genos_abi::USER_IMAGE_LAYOUT_VERSION,
                    1 << 63,
                    0,
                    0,
                    0
                ]
            ),
            Err(SyscallError::UnsupportedVersion)
        );
    }

    #[test]
    fn pause_requires_a_handle_and_exact_mode_and_reserved_fields() {
        let call = genos_abi::USER_SYSCALL_PROCESS_PAUSE;
        for mode in [0, 1] {
            assert_eq!(
                dispatch(call, [7, mode, 0, 0, 0, 0]),
                Ok(SyscallAction::ProcessPause {
                    handle: 7,
                    paused: mode == 1
                })
            );
        }
        for args in [
            [0; 6],
            [7, 2, 0, 0, 0, 0],
            [7, 0, 1, 0, 0, 0],
            [7, 1, 0, 0, 0, 1],
        ] {
            assert_eq!(dispatch(call, args), Err(SyscallError::InvalidArgument));
        }
    }

    #[test]
    fn dns_id_rejects_all_reserved_arguments() {
        let call = genos_abi::USER_SYSCALL_DNS_ID;
        assert_eq!(dispatch(call, [0; 6]), Ok(SyscallAction::DnsId));
        for i in 0..6 {
            let mut args = [0; 6];
            args[i] = 1;
            assert_eq!(dispatch(call, args), Err(SyscallError::InvalidArgument));
        }
    }

    #[test]
    fn uptime_is_scalar_and_rejects_all_reserved_arguments() {
        let call = genos_abi::USER_SYSCALL_UPTIME;
        assert_eq!(dispatch(call, [0; 6]), Ok(SyscallAction::Uptime));
        for index in 0..6 {
            let mut args = [0; 6];
            args[index] = 1;
            assert_eq!(dispatch(call, args), Err(SyscallError::InvalidArgument));
        }
    }

    #[test]
    fn optional_heap_contract_rejects_unknown_versions_features_and_reserved_arguments() {
        let abi = genos_abi::USER_ABI_VERSION;
        let layout = genos_abi::USER_IMAGE_LAYOUT_VERSION;
        for features in [
            0,
            genos_abi::USER_FEATURE_OWNED_HEAP,
            genos_abi::USER_FEATURE_STORED_PROGRAMS,
            genos_abi::USER_FEATURES,
        ] {
            assert_eq!(
                dispatch(
                    SYSCALL_CHECK_COMPATIBILITY,
                    [abi, layout, features, 0, 0, 0]
                ),
                Ok(SyscallAction::Return(0))
            );
        }
        for args in [
            [0, layout, 0, 0, 0, 0],
            [abi + 1, layout, 0, 0, 0, 0],
            [abi, 0, 0, 0, 0, 0],
            [abi, layout + 1, 0, 0, 0, 0],
            [abi, layout, 1 << 63, 0, 0, 0],
        ] {
            assert_eq!(
                dispatch(SYSCALL_CHECK_COMPATIBILITY, args),
                Err(SyscallError::UnsupportedVersion)
            );
        }
        assert_eq!(
            error_code(SyscallError::UnsupportedVersion),
            genos_abi::USER_ERROR_UNSUPPORTED_VERSION
        );
        assert_eq!(
            dispatch(SYSCALL_HEAP_MAP, [32, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::HeapMap { pages: 32 })
        );
        for (number, args) in [
            (SYSCALL_CHECK_COMPATIBILITY, [abi, layout, 0, 1, 0, 0]),
            (SYSCALL_HEAP_MAP, [0; 6]),
            (SYSCALL_HEAP_MAP, [33, 0, 0, 0, 0, 0]),
            (SYSCALL_HEAP_MAP, [1, 1, 0, 0, 0, 0]),
            (SYSCALL_HEAP_UNMAP, [1, 0, 0, 0, 0, 0]),
            (SYSCALL_HEAP_UNMAP, [1, 1, 1, 0, 0, 0]),
        ] {
            assert_eq!(dispatch(number, args), Err(SyscallError::InvalidArgument));
        }
    }

    #[test]
    fn empty_file_io_ignores_addresses_but_preserves_shape_and_handle_admission() {
        for address in [0, 1, u64::MAX] {
            assert_eq!(
                dispatch(SYSCALL_READ_HANDLE, [7, address, 0, 0, 0, 0]),
                Ok(SyscallAction::ReadHandle {
                    handle: 7,
                    output_address: address,
                    output_capacity: 0,
                })
            );
            assert_eq!(
                dispatch(SYSCALL_WRITE_HANDLE, [7, address, 0, 0, 0, 0]),
                Ok(SyscallAction::WriteHandle {
                    handle: 7,
                    input_address: address,
                    input_length: 0,
                })
            );
        }
        for (number, limit) in [
            (SYSCALL_READ_HANDLE, genos_abi::USER_FILE_READ_MAX),
            (SYSCALL_WRITE_HANDLE, genos_abi::USER_FILE_WRITE_MAX),
        ] {
            for args in [
                [0; 6],
                [7, 0, 1, 0, 0, 0],
                [7, 1, limit as u64 + 1, 0, 0, 0],
                [7, 0, 0, 1, 0, 0],
                [7, 0, 0, 0, 1, 0],
                [7, 0, 0, 0, 0, 1],
            ] {
                assert_eq!(dispatch(number, args), Err(SyscallError::InvalidArgument));
            }
        }
    }

    #[test]
    fn directory_syscalls_admit_only_bounded_exact_shapes() {
        assert_eq!(
            dispatch(SYSCALL_SET_WORKING_DIRECTORY, [7, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::SetWorkingDirectory { handle: 7 })
        );
        assert_eq!(
            dispatch(SYSCALL_WORKING_DIRECTORY, [0x5000, 64, 0, 0, 0, 0]),
            Ok(SyscallAction::WorkingDirectory {
                output_address: 0x5000,
                output_capacity: 64
            })
        );
        for args in [[0; 6], [7, 1, 0, 0, 0, 0]] {
            assert_eq!(
                dispatch(SYSCALL_SET_WORKING_DIRECTORY, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        for args in [
            [0, 64, 0, 0, 0, 0],
            [0x5000, 0, 0, 0, 0, 0],
            [0x5000, 65, 0, 0, 0, 0],
            [0x5000, 64, 1, 0, 0, 0],
        ] {
            assert_eq!(
                dispatch(SYSCALL_WORKING_DIRECTORY, args),
                Err(SyscallError::InvalidArgument)
            );
        }
    }

    #[test]
    fn console_capabilities_are_tagged_exact_and_process_local() {
        let owned = console_handle(16, 7);
        assert!(console_capability_valid(owned, owned));
        assert!(!console_capability_valid(0, 0));
        assert!(!console_capability_valid(owned, console_handle(17, 7)));
        assert!(!console_capability_valid(owned, console_handle(16, 8)));
        assert!(!console_capability_valid(owned, owned & !(0xff << 56)));
    }

    #[test]
    fn lifecycle_capabilities_are_tagged_and_exact() {
        let owned = lifecycle_handle(19);
        assert!(lifecycle_capability_valid(owned, owned));
        assert!(!lifecycle_capability_valid(0, 0));
        assert!(!lifecycle_capability_valid(owned, lifecycle_handle(20)));
        assert!(!lifecycle_capability_valid(owned, owned & !(0xff << 56)));
    }

    #[test]
    fn known_calls_have_stable_results() {
        assert_eq!(
            dispatch(SYSCALL_PING, [0; 6]),
            Ok(SyscallAction::Return(PING_REPLY))
        );
        assert_eq!(
            dispatch(SYSCALL_ABI_VERSION, [0; 6]),
            Ok(SyscallAction::Return(USER_ABI_VERSION))
        );
        assert_eq!(
            dispatch(SYSCALL_EXIT, [7, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::Exit(7))
        );
        assert_eq!(dispatch(SYSCALL_YIELD, [0; 6]), Ok(SyscallAction::Yield));
        assert_eq!(
            dispatch(SYSCALL_REPORT, [0x4000, 8, 0, 0, 0, 0]),
            Ok(SyscallAction::Report {
                address: 0x4000,
                length: 8
            })
        );
        assert_eq!(
            dispatch(SYSCALL_WRITE, [0x5000, 12, 0, 0, 0, 0]),
            Ok(SyscallAction::Write {
                address: 0x5000,
                length: 12
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SLEEP, [25, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::Sleep { ticks: 25 })
        );
        assert_eq!(
            dispatch(SYSCALL_WAIT_CHILD, [8, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::WaitChild { pid: 8 })
        );
        assert_eq!(
            dispatch(
                SYSCALL_SYSTEM_INFO,
                [
                    0x6000,
                    core::mem::size_of::<genos_abi::UserSystemInfo>() as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            ),
            Ok(SyscallAction::SystemInfo {
                address: 0x6000,
                length: core::mem::size_of::<genos_abi::UserSystemInfo>() as u64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_READ_FILE, [0x5000, 11, 0x6000, 128, 0, 0]),
            Ok(SyscallAction::ReadFile {
                path_address: 0x5000,
                path_length: 11,
                output_address: 0x6000,
                output_capacity: 128
            })
        );
        assert_eq!(
            dispatch(SYSCALL_OPEN_FILE, [0x5000, 11, 0, 0, 0, 0]),
            Ok(SyscallAction::OpenFile {
                path_address: 0x5000,
                path_length: 11,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_READ_HANDLE, [0x101, 0x6000, 64, 0, 0, 0]),
            Ok(SyscallAction::ReadHandle {
                handle: 0x101,
                output_address: 0x6000,
                output_capacity: 64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_STAT_HANDLE, [0x101, 0x6000, 32, 0, 0, 0]),
            Ok(SyscallAction::StatHandle {
                handle: 0x101,
                output_address: 0x6000,
                output_length: 32,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_CLOSE_HANDLE, [0x101, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::CloseHandle { handle: 0x101 })
        );
        assert_eq!(
            dispatch(SYSCALL_OPEN_FILE_WITH_RIGHTS, [0x5000, 14, 3, 0, 0, 0]),
            Ok(SyscallAction::OpenFileWithRights {
                path_address: 0x5000,
                path_length: 14,
                rights: 3,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_WRITE_HANDLE, [0x101, 0x6000, 64, 0, 0, 0]),
            Ok(SyscallAction::WriteHandle {
                handle: 0x101,
                input_address: 0x6000,
                input_length: 64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_WAIT_INPUT, [0x6000, 32, 1, 0, 0, 0]),
            Ok(SyscallAction::WaitInput {
                output_address: 0x6000,
                output_length: 32,
                mask: 1,
                timed: false,
            })
        );
        assert!(matches!(
            dispatch(SYSCALL_WAIT_INPUT, [0x6000, 32, 1, 1, 0, 0]),
            Ok(SyscallAction::WaitInput { timed: true, .. })
        ));
        for tail in [[2, 0, 0], [1, 1, 0], [1, 0, 1]] {
            assert_eq!(
                dispatch(
                    SYSCALL_WAIT_INPUT,
                    [0x6000, 32, 1, tail[0], tail[1], tail[2]]
                ),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(SYSCALL_CREATE_ENDPOINT, [0; 6]),
            Ok(SyscallAction::CreateEndpoint)
        );
        assert_eq!(
            dispatch(SYSCALL_CONNECT_ENDPOINT, [3, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::ConnectEndpoint { pid: 3 })
        );
        assert_eq!(
            dispatch(SYSCALL_SEND_ENDPOINT, [0x201, 0xfeed, 0, 0, 0, 0]),
            Ok(SyscallAction::SendEndpoint {
                handle: 0x201,
                value: 0xfeed,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_RECEIVE_ENDPOINT, [0x201, 0x6000, 16, 0, 0, 0]),
            Ok(SyscallAction::ReceiveEndpoint {
                handle: 0x201,
                output_address: 0x6000,
                output_length: 16,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_CLOSE_ENDPOINT, [0x201, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::CloseEndpoint { handle: 0x201 })
        );
        assert_eq!(
            dispatch(SYSCALL_CONSOLE_WRITE, [0xc1, 0x6000, 12, 1, 0, 0]),
            Ok(SyscallAction::ConsoleWrite {
                handle: 0xc1,
                address: 0x6000,
                length: 12,
                kind: 1,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_CONSOLE_SET_INPUT, [0xc1, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::ConsoleSetInput {
                handle: 0xc1,
                address: 0,
                length: 0,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_CONSOLE_CLEAR, [0xc1, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::ConsoleClear { handle: 0xc1 })
        );
        assert_eq!(
            dispatch(SYSCALL_READ_DIRECTORY, [0x101, 3, 0x6000, 96, 0, 0]),
            Ok(SyscallAction::ReadDirectory {
                handle: 0x101,
                cursor: 3,
                output_address: 0x6000,
                output_length: 96,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_TRUNCATE_HANDLE, [0x101, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::TruncateHandle { handle: 0x101 })
        );
        assert_eq!(
            dispatch(SYSCALL_PROCESS_LAUNCH, [0xc201, 1, 1, 0, 0, 0]),
            Ok(SyscallAction::ProcessLaunch {
                supervisor: 0xc201,
                image: 1,
                mode: 1,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_PROCESS_STATUS, [0xd101, 0x6000, 64, 0, 0, 0]),
            Ok(SyscallAction::ProcessStatus {
                handle: 0xd101,
                output_address: 0x6000,
                output_length: 64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_PROCESS_KILL, [0xd101, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::ProcessKill { handle: 0xd101 })
        );
        assert_eq!(
            dispatch(SYSCALL_PROCESS_REAP, [0xd101, 0x6000, 64, 0, 0, 0]),
            Ok(SyscallAction::ProcessReap {
                handle: 0xd101,
                output_address: 0x6000,
                output_length: 64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_CREATE_DIRECTORY, [0x101, 0x5000, 5, 0, 0, 0]),
            Ok(SyscallAction::CreateDirectory {
                parent: 0x101,
                name_address: 0x5000,
                name_length: 5,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_REMOVE_PATH, [0x101, 0x5000, 5, 0, 0, 0]),
            Ok(SyscallAction::RemovePath {
                parent: 0x101,
                name_address: 0x5000,
                name_length: 5,
            })
        );
        assert_eq!(
            dispatch(
                SYSCALL_SOCKET_OPEN,
                [genos_abi::USER_SOCKET_PROTOCOL_ICMP_ECHO, 0, 0, 0, 0, 0]
            ),
            Ok(SyscallAction::SocketOpen {
                protocol: genos_abi::USER_SOCKET_PROTOCOL_ICMP_ECHO
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_OPEN, [1, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketOpen { protocol: 1 })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_CONNECT, [0xe701, 0x0a00_0202, 443, 0, 0, 0]),
            Ok(SyscallAction::SocketConnect {
                handle: 0xe701,
                target: 0x0a00_0202,
                port: 443,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_BIND, [0xe701, 18081, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketBind {
                handle: 0xe701,
                port: 18081,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_LISTEN, [0xe701, 2, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketListen {
                handle: 0xe701,
                backlog: 2,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_ACCEPT, [0xe701, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketAccept { handle: 0xe701 })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_SEND, [0xe701, 0x5000, 64, 0, 0, 0]),
            Ok(SyscallAction::SocketSend {
                handle: 0xe701,
                input_address: 0x5000,
                input_length: 64,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_RECEIVE, [0xe701, 0x6000, 128, 0, 0, 0]),
            Ok(SyscallAction::SocketReceive {
                handle: 0xe701,
                output_address: 0x6000,
                output_capacity: 128,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_STATUS, [0xe701, 0x6000, 40, 0, 0, 0]),
            Ok(SyscallAction::SocketStatus {
                handle: 0xe701,
                output_address: 0x6000,
                output_length: 40,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_WAIT, [0xe701, 9, 25, 0, 0, 0]),
            Ok(SyscallAction::SocketWait {
                handle: 0xe701,
                readiness: 9,
                timeout_ticks: 25,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_SHUTDOWN, [0xe701, 3, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketShutdown {
                handle: 0xe701,
                direction: 3,
            })
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_CLOSE, [0xe701, 0, 0, 0, 0, 0]),
            Ok(SyscallAction::SocketClose { handle: 0xe701 })
        );
    }

    #[test]
    fn denied_calls_keep_the_unknown_number_reply_outside_sealed_profiles() {
        use crate::sandbox::Profile;
        let unknown = genos_abi::USER_ERROR_UNKNOWN_SYSCALL;
        let denied = genos_abi::USER_ERROR_INVALID_ARGUMENT;
        // The Ring 3 integer probe fills every argument, so arguments must not
        // change how a missing number is reported.
        for args in [[0; 6], [u64::MAX; 6]] {
            for number in [74, 99, 255, 0x1234_5678_9abc_def0, u64::MAX] {
                for profile in [
                    Profile::Basic,
                    Profile::Output,
                    Profile::Console,
                    Profile::ArgumentReader,
                    Profile::NoteWriter,
                    Profile::Input,
                    Profile::Coordination,
                    Profile::Pipeline,
                    Profile::Resolver,
                    Profile::StreamListener,
                ] {
                    assert!(!profile.allows_syscall(number));
                    assert_eq!(denied_code(profile, number, args), unknown);
                }
                for profile in [
                    Profile::EndpointService,
                    Profile::ScopedReader,
                    Profile::ScopedWriter,
                ] {
                    assert_eq!(denied_code(profile, number, args), denied);
                }
            }
            // A call that exists stays an ordinary denial, valid or malformed.
            for number in [
                SYSCALL_WRITE,
                SYSCALL_SOCKET_OPEN,
                genos_abi::USER_SYSCALL_HEAP_MAP,
                genos_abi::USER_SYSCALL_FILE_TOOL,
                genos_abi::USER_SYSCALL_POWER,
            ] {
                assert!(!Profile::Basic.allows_syscall(number));
                assert_eq!(denied_code(Profile::Basic, number, args), denied);
            }
        }
    }

    #[test]
    fn legacy_message_calls_are_reserved_and_unimplemented() {
        assert_eq!(
            dispatch(SYSCALL_SEND, [7, 0xfeed, 0, 0, 0, 0]),
            Err(SyscallError::UnknownNumber)
        );
        assert_eq!(
            dispatch(SYSCALL_SEND, [0; 6]),
            Err(SyscallError::UnknownNumber)
        );
        assert_eq!(
            dispatch(SYSCALL_RECEIVE, [0; 6]),
            Err(SyscallError::UnknownNumber)
        );
    }

    #[test]
    fn syscall_arguments_are_rejected_before_dispatch() {
        assert_eq!(
            dispatch(SYSCALL_PING, [1, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_EXIT, [256, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_REPORT, [0, 8, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_REPORT, [0x4000, 16, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_WRITE, [0x4000, 81, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SLEEP, [0; 6]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SEND, [0, 1, 0, 0, 0, 0]),
            Err(SyscallError::UnknownNumber)
        );
        assert_eq!(
            dispatch(SYSCALL_SYSTEM_INFO, [0x6000, 39, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_READ_FILE, [0x5000, 65, 0x6000, 128, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_READ_FILE, [0x5000, 11, 0x6000, 129, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_OPEN_FILE, [0x5000, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_READ_HANDLE, [0, 0x6000, 64, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_STAT_HANDLE, [0x101, 0x6000, 31, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_CLOSE_HANDLE, [0, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_OPEN_FILE_WITH_RIGHTS, [0x5000, 14, 8, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_WRITE_HANDLE, [0x101, 0x6000, 129, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_TRUNCATE_HANDLE, [0, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_CREATE_DIRECTORY, [0x101, 0, 5, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_REMOVE_PATH, [0x101, 0x5000, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_WAIT_INPUT, [0x6000, 31, 1, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_WAIT_INPUT, [0x6000, 32, 4, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_OPEN, [4, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_CONNECT, [0xe701, 0, 443, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_BIND, [0xe701, 1023, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_LISTEN, [0xe701, 3, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_ACCEPT, [0, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_SEND, [0xe701, 0x5000, 129, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(
            dispatch(SYSCALL_SOCKET_STATUS, [0xe701, 0x6000, 39, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        for args in [
            [0, 1, 25, 0, 0, 0],
            [0xe701, 0, 25, 0, 0, 0],
            [0xe701, genos_abi::USER_SOCKET_READY_MASK + 1, 25, 0, 0, 0],
            [0xe701, 1, 0, 0, 0, 0],
            [
                0xe701,
                1,
                genos_abi::USER_SOCKET_WAIT_MAX_TICKS + 1,
                0,
                0,
                0,
            ],
        ] {
            assert_eq!(
                dispatch(SYSCALL_SOCKET_WAIT, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(SYSCALL_SOCKET_SHUTDOWN, [0xe701, 0, 0, 0, 0, 0]),
            Err(SyscallError::InvalidArgument)
        );
        assert_eq!(dispatch(99, [0; 6]), Err(SyscallError::UnknownNumber));
    }

    #[test]
    fn user_buffers_must_stay_inside_the_owned_mapping() {
        assert!(validate_user_buffer(0x4000, 8, 0x4000, 0x1000));
        assert!(validate_user_buffer(0x4ff8, 8, 0x4000, 0x1000));
        assert!(!validate_user_buffer(0x3fff, 8, 0x4000, 0x1000));
        assert!(!validate_user_buffer(0x4ff9, 8, 0x4000, 0x1000));
        assert!(!validate_user_buffer(u64::MAX - 3, 8, 0x4000, 0x1000));
        assert!(!validate_user_buffer(0x4000, 0, 0x4000, 0x1000));
    }
    #[test]
    fn explicit_spawn_requires_complete_fixed_shape() {
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    genos_abi::USER_IMAGE_LAYOUT_VERSION,
                    genos_abi::USER_FEATURE_SPAWN_EXPLICIT,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
        let valid = [1, 0x1000, genos_abi::native_spawn::SIZE as u64, 0, 0, 0];
        assert_eq!(
            dispatch(genos_abi::USER_SYSCALL_SPAWN_EXPLICIT, valid),
            Ok(SyscallAction::SpawnExplicit {
                supervisor: 1,
                address: 0x1000,
                length: valid[2]
            })
        );
        for index in 0..6 {
            let mut bad = valid;
            bad[index] = if index < 3 { 0 } else { 1 };
            assert_eq!(
                dispatch(genos_abi::USER_SYSCALL_SPAWN_EXPLICIT, bad),
                Err(SyscallError::InvalidArgument)
            );
        }
        let mut bad = valid;
        bad[2] += 1;
        assert_eq!(
            dispatch(genos_abi::USER_SYSCALL_SPAWN_EXPLICIT, bad),
            Err(SyscallError::InvalidArgument)
        );
    }

    #[test]
    fn granted_spawn_requires_explicit_bounded_extensions() {
        let call = genos_abi::USER_SYSCALL_SPAWN_GRANTED;
        let good = [1, 2, genos_abi::native_spawn::SIZE as u64, 3, 1, 0];
        assert_eq!(
            dispatch(call, good),
            Ok(SyscallAction::SpawnGranted {
                supervisor: 1,
                address: 2,
                file: 3,
                writable: true
            })
        );
        for (i, value) in [(0, 0), (1, 0), (2, 0), (4, 2), (5, 1)] {
            let mut bad = good;
            bad[i] = value;
            assert_eq!(dispatch(call, bad), Err(SyscallError::InvalidArgument));
        }
        assert!(dispatch(call, [1, 2, good[2], 0, 0, 0]).is_err());
    }

    #[test]
    fn pipeline_spawn_requires_bounded_argument_and_distinct_streams() {
        assert_eq!(
            dispatch(genos_abi::USER_SYSCALL_PIPELINE_SPAWN, [1, 2, 3, 64, 4, 5]),
            Ok(SyscallAction::PipelineSpawn {
                supervisor: 1,
                executable: 2,
                argument_address: 3,
                argument_length: 64,
                reader: 4,
                writer: 5
            })
        );
        for args in [
            [0, 2, 3, 1, 4, 5],
            [1, 0, 3, 1, 4, 5],
            [1, 2, 0, 1, 4, 5],
            [1, 2, 3, 0, 4, 5],
            [1, 2, 3, 65, 4, 5],
            [1, 2, 3, 1, 0, 5],
            [1, 2, 3, 1, 4, 0],
            [1, 2, 3, 1, 4, 4],
        ] {
            assert_eq!(
                dispatch(genos_abi::USER_SYSCALL_PIPELINE_SPAWN, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(
                SYSCALL_CHECK_COMPATIBILITY,
                [
                    USER_ABI_VERSION,
                    genos_abi::USER_IMAGE_LAYOUT_VERSION,
                    genos_abi::USER_FEATURE_PIPELINES,
                    0,
                    0,
                    0
                ]
            ),
            Ok(SyscallAction::Return(0))
        );
    }

    #[test]
    fn stored_program_calls_reject_unbounded_and_reserved_shapes() {
        assert_eq!(
            dispatch(SYSCALL_EXECUTABLE_OPEN, [0x1000, 2, 0, 0, 0, 0]),
            Ok(SyscallAction::ExecutableOpen {
                name_address: 0x1000,
                name_length: 2
            })
        );
        for args in [
            [0, 2, 0, 0, 0, 0],
            [1, 0, 0, 0, 0, 0],
            [1, 17, 0, 0, 0, 0],
            [1, 2, 1, 0, 0, 0],
        ] {
            assert_eq!(
                dispatch(SYSCALL_EXECUTABLE_OPEN, args),
                Err(SyscallError::InvalidArgument)
            );
        }
        assert_eq!(
            dispatch(SYSCALL_NATIVE_SPAWN, [1, 2, 3, 64, 0, 0]),
            Ok(SyscallAction::NativeSpawn {
                supervisor: 1,
                executable: 2,
                argument_address: 3,
                argument_length: 64
            })
        );
        for args in [
            [0, 2, 3, 1, 0, 0],
            [1, 0, 3, 1, 0, 0],
            [1, 2, 0, 1, 0, 0],
            [1, 2, 3, 0, 0, 0],
            [1, 2, 3, 65, 0, 0],
            [1, 2, 3, 1, 1, 0],
            [1, 2, 3, 1, 0, 1],
        ] {
            assert_eq!(
                dispatch(SYSCALL_NATIVE_SPAWN, args),
                Err(SyscallError::InvalidArgument)
            );
        }
    }
    #[test]
    fn process_quota_requires_exact_bounded_arguments() {
        use genos_abi::*;
        for limit in 0..=USER_PROCESS_HANDLE_CAPACITY {
            assert_eq!(
                dispatch(
                    USER_SYSCALL_PROCESS_QUOTA,
                    [7, USER_PROCESS_QUOTA_SET, limit, 0, 0, 0]
                ),
                Ok(SyscallAction::ProcessQuota {
                    supervisor: 7,
                    operation: USER_PROCESS_QUOTA_SET,
                    limit
                })
            );
        }
        assert_eq!(
            dispatch(
                USER_SYSCALL_PROCESS_QUOTA,
                [7, USER_PROCESS_QUOTA_GET, 0, 0, 0, 0]
            ),
            Ok(SyscallAction::ProcessQuota {
                supervisor: 7,
                operation: USER_PROCESS_QUOTA_GET,
                limit: 0
            })
        );
        for args in [
            [0, 0, 0, 0, 0, 0],
            [7, 0, 1, 0, 0, 0],
            [7, 2, 0, 0, 0, 0],
            [7, 1, USER_PROCESS_HANDLE_CAPACITY + 1, 0, 0, 0],
            [7, 1, u64::MAX, 0, 0, 0],
            [7, 1, 0, 1, 0, 0],
            [7, 0, 0, 0, 1, 0],
            [7, 0, 0, 0, 0, 1],
        ] {
            assert_eq!(
                dispatch(USER_SYSCALL_PROCESS_QUOTA, args),
                Err(SyscallError::InvalidArgument)
            );
        }
    }
}
