use genos_abi::{
    UserChannelMessage, UserDirectoryEntry, UserFileStat, UserInputEvent, UserNetworkConfig,
    UserProcessHeader, UserProcessStatus, UserSocketStatus, UserSystemInfo, USER_ABI_VERSION,
    USER_CHANNEL_MESSAGE_SIZE, USER_CONSOLE_LINE_ERROR, USER_CONSOLE_LINE_OUTPUT,
    USER_CONSOLE_LINE_PROMPT, USER_CONSOLE_LINE_STATUS, USER_CONSOLE_TEXT_MAX,
    USER_ENDPOINT_HANDLE_CAPACITY, USER_ENDPOINT_QUEUE_CAPACITY, USER_ERROR_INVALID_ARGUMENT,
    USER_ERROR_TIMED_OUT, USER_ERROR_UNAVAILABLE, USER_ERROR_UNKNOWN_SYSCALL,
    USER_ERROR_WOULD_BLOCK, USER_EXECUTABLE_PAGE_CAPACITY, USER_FILE_HANDLE_CAPACITY,
    USER_FILE_KIND_DIRECTORY, USER_FILE_KIND_REGULAR, USER_FILE_READ_MAX, USER_FILE_RIGHTS_MASK,
    USER_FILE_RIGHT_MANAGE, USER_FILE_RIGHT_READ, USER_FILE_RIGHT_WRITE, USER_FILE_WRITE_MAX,
    USER_IMAGE_LAYOUT_VERSION, USER_INPUT_KIND_KEY, USER_INPUT_KIND_POINTER_BUTTON,
    USER_INPUT_KIND_POINTER_MOVE, USER_INPUT_MASK_ALL, USER_INPUT_MASK_KEYBOARD,
    USER_INPUT_MASK_POINTER, USER_KEY_ARROW_DOWN, USER_KEY_ARROW_LEFT, USER_KEY_ARROW_RIGHT,
    USER_KEY_ARROW_UP, USER_KEY_BACKSPACE, USER_KEY_CANCEL, USER_KEY_CHAR, USER_KEY_DELETE,
    USER_KEY_END, USER_KEY_ENTER, USER_KEY_ESCAPE, USER_KEY_HOME, USER_KEY_TAB,
    USER_MESSAGE_CAPACITY, USER_PAGE_SIZE, USER_POINTER_BUTTON_LEFT, USER_POINTER_BUTTON_MIDDLE,
    USER_POINTER_BUTTON_RIGHT, USER_SOCKET_BUFFER_CAPACITY, USER_SOCKET_HANDLE_CAPACITY,
    USER_SOCKET_LISTENER_BACKLOG_CAPACITY, USER_SOCKET_LISTENER_PORT_MIN,
    USER_SOCKET_PROTOCOL_TCP_STREAM, USER_SOCKET_PROTOCOL_UDP, USER_SOCKET_READY_ACCEPT,
    USER_SOCKET_READY_MASK, USER_SOCKET_SHUTDOWN_BOTH, USER_SOCKET_STATE_BOUND,
    USER_SOCKET_STATE_CONNECTING, USER_SOCKET_STATE_LISTENING, USER_SOCKET_WAIT_MAX_TICKS,
    USER_SYSCALL_CLOSE_ENDPOINT, USER_SYSCALL_CONNECT_ENDPOINT, USER_SYSCALL_CONSOLE_CLEAR,
    USER_SYSCALL_CONSOLE_SET_INPUT, USER_SYSCALL_CONSOLE_WRITE, USER_SYSCALL_CREATE_DIRECTORY,
    USER_SYSCALL_CREATE_ENDPOINT, USER_SYSCALL_NETWORK_CONFIG, USER_SYSCALL_PROCESS_KILL,
    USER_SYSCALL_PROCESS_LAUNCH, USER_SYSCALL_PROCESS_REAP, USER_SYSCALL_PROCESS_STATUS,
    USER_SYSCALL_RECEIVE_ENDPOINT, USER_SYSCALL_REMOVE_PATH, USER_SYSCALL_SEND_ENDPOINT,
    USER_SYSCALL_SOCKET_ACCEPT, USER_SYSCALL_SOCKET_BIND, USER_SYSCALL_SOCKET_CLOSE,
    USER_SYSCALL_SOCKET_CONNECT, USER_SYSCALL_SOCKET_LISTEN, USER_SYSCALL_SOCKET_OPEN,
    USER_SYSCALL_SOCKET_RECEIVE, USER_SYSCALL_SOCKET_SEND, USER_SYSCALL_SOCKET_SHUTDOWN,
    USER_SYSCALL_SOCKET_STATUS, USER_SYSCALL_SOCKET_WAIT, USER_SYSCALL_TCP_EXCHANGE,
    USER_SYSCALL_TRUNCATE_HANDLE, USER_SYSCALL_UDP_EXCHANGE, USER_TIMER_HZ, USER_WRITABLE_PREFIX,
};

#[test]
fn system_info_copy_out_layout_is_stable() {
    assert_eq!(core::mem::size_of::<UserSystemInfo>(), 160);
    assert_eq!(core::mem::align_of::<UserSystemInfo>(), 8);
    assert_eq!(core::mem::offset_of!(UserSystemInfo, abi_version), 0);
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, file_handle_capacity),
        40
    );
    assert_eq!(core::mem::offset_of!(UserSystemInfo, max_file_write), 48);
    assert_eq!(core::mem::offset_of!(UserSystemInfo, input_event_size), 56);
    assert_eq!(core::mem::offset_of!(UserSystemInfo, input_mask), 64);
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, endpoint_handle_capacity),
        72
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, channel_message_size),
        80
    );
    assert_eq!(UserSystemInfo::empty().abi_version, 0);
    assert_eq!(UserSystemInfo::empty().endpoint_handle_capacity, 0);
    assert_eq!(UserSystemInfo::empty().channel_message_size, 0);
    assert_eq!(UserSystemInfo::empty().directory_entry_size, 0);
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, directory_entry_size),
        88
    );
    assert_eq!(core::mem::offset_of!(UserSystemInfo, max_path_length), 96);
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, process_status_size),
        104
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, process_handle_capacity),
        112
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, image_layout_version),
        120
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, executable_page_capacity),
        128
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, socket_handle_capacity),
        136
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, socket_buffer_capacity),
        144
    );
    assert_eq!(
        core::mem::offset_of!(UserSystemInfo, socket_status_size),
        152
    );
    assert_eq!(core::mem::size_of::<UserDirectoryEntry>(), 96);
    assert_eq!(core::mem::align_of::<UserDirectoryEntry>(), 8);
    assert_eq!(core::mem::offset_of!(UserDirectoryEntry, name), 32);
    assert_eq!(UserDirectoryEntry::empty().name_length, 0);
    assert_eq!(USER_ABI_VERSION, 19);
    assert_eq!(USER_IMAGE_LAYOUT_VERSION, 2);
    assert_eq!(USER_EXECUTABLE_PAGE_CAPACITY, 8);
    assert_eq!(USER_MESSAGE_CAPACITY, 4);
    assert_eq!(USER_FILE_READ_MAX, 128);
    assert_eq!(USER_PAGE_SIZE, 4096);
    assert_eq!(USER_TIMER_HZ, 100);
    assert_eq!(USER_FILE_HANDLE_CAPACITY, 4);
    assert_eq!(USER_FILE_WRITE_MAX, 128);
    assert_eq!(core::mem::size_of::<UserProcessStatus>(), 64);
    assert_eq!(core::mem::align_of::<UserProcessStatus>(), 8);
    assert_eq!(core::mem::offset_of!(UserProcessStatus, state), 24);
    assert_eq!(core::mem::offset_of!(UserProcessStatus, preemptions), 48);
    assert_eq!(UserProcessStatus::empty().instance_id, 0);
}

#[test]
fn nonblocking_socket_contract_is_stable() {
    assert_eq!(core::mem::size_of::<UserSocketStatus>(), 40);
    assert_eq!(core::mem::align_of::<UserSocketStatus>(), 8);
    assert_eq!(core::mem::offset_of!(UserSocketStatus, readiness), 16);
    assert_eq!(UserSocketStatus::empty().state, 0);
    assert_eq!(USER_SOCKET_HANDLE_CAPACITY, 4);
    assert_eq!(USER_SOCKET_BUFFER_CAPACITY, 128);
    assert_eq!(USER_SOCKET_PROTOCOL_UDP, 1);
    assert_eq!(USER_SOCKET_PROTOCOL_TCP_STREAM, 2);
    assert_eq!(USER_SOCKET_STATE_CONNECTING, 2);
    assert_eq!(USER_SOCKET_STATE_BOUND, 8);
    assert_eq!(USER_SOCKET_STATE_LISTENING, 9);
    assert_eq!(USER_SOCKET_READY_ACCEPT, 32);
    assert_eq!(USER_SOCKET_READY_MASK, 63);
    assert_eq!(USER_SOCKET_WAIT_MAX_TICKS, 10_000);
    assert_eq!(USER_SOCKET_LISTENER_BACKLOG_CAPACITY, 2);
    assert_eq!(USER_SOCKET_LISTENER_PORT_MIN, 1024);
    assert_eq!(USER_SOCKET_SHUTDOWN_BOTH, 3);
    assert_eq!(USER_ERROR_TIMED_OUT, u64::MAX - 4);
    assert_eq!(USER_SYSCALL_SOCKET_WAIT, 48);
    assert_eq!(USER_ERROR_WOULD_BLOCK, u64::MAX - 3);
    assert_eq!(USER_SYSCALL_SOCKET_OPEN, 38);
    assert_eq!(USER_SYSCALL_SOCKET_CONNECT, 39);
    assert_eq!(USER_SYSCALL_SOCKET_SEND, 40);
    assert_eq!(USER_SYSCALL_SOCKET_RECEIVE, 41);
    assert_eq!(USER_SYSCALL_SOCKET_STATUS, 42);
    assert_eq!(USER_SYSCALL_SOCKET_SHUTDOWN, 43);
    assert_eq!(USER_SYSCALL_SOCKET_CLOSE, 44);
    assert_eq!(USER_SYSCALL_SOCKET_BIND, 45);
    assert_eq!(USER_SYSCALL_SOCKET_LISTEN, 46);
    assert_eq!(USER_SYSCALL_SOCKET_ACCEPT, 47);
}

#[test]
fn network_config_and_exchange_calls_are_stable() {
    assert_eq!(core::mem::size_of::<UserNetworkConfig>(), 24);
    assert_eq!(USER_SYSCALL_NETWORK_CONFIG, 35);
    assert_eq!(USER_SYSCALL_UDP_EXCHANGE, 36);
    assert_eq!(USER_SYSCALL_TCP_EXCHANGE, 37);
    assert_eq!(UserNetworkConfig::empty().address, 0);
}

#[test]
fn channel_message_layout_and_endpoint_constants_are_stable() {
    assert_eq!(core::mem::size_of::<UserChannelMessage>(), 16);
    assert_eq!(core::mem::align_of::<UserChannelMessage>(), 8);
    assert_eq!(core::mem::offset_of!(UserChannelMessage, sender_pid), 0);
    assert_eq!(core::mem::offset_of!(UserChannelMessage, value), 8);
    assert_eq!(UserChannelMessage::empty().sender_pid, 0);
    assert_eq!(UserChannelMessage::empty().value, 0);
    assert_eq!(USER_CHANNEL_MESSAGE_SIZE, 16);
    assert_eq!(USER_ENDPOINT_HANDLE_CAPACITY, 4);
    assert_eq!(USER_ENDPOINT_QUEUE_CAPACITY, 4);
    assert_eq!(USER_SYSCALL_CREATE_ENDPOINT, 19);
    assert_eq!(USER_SYSCALL_CONNECT_ENDPOINT, 20);
    assert_eq!(USER_SYSCALL_SEND_ENDPOINT, 21);
    assert_eq!(USER_SYSCALL_RECEIVE_ENDPOINT, 22);
    assert_eq!(USER_SYSCALL_CLOSE_ENDPOINT, 23);
    assert_eq!(USER_SYSCALL_CONSOLE_WRITE, 24);
    assert_eq!(USER_SYSCALL_CONSOLE_SET_INPUT, 25);
    assert_eq!(USER_SYSCALL_CONSOLE_CLEAR, 26);
    assert_eq!(genos_abi::USER_SYSCALL_READ_DIRECTORY, 27);
    assert_eq!(USER_SYSCALL_TRUNCATE_HANDLE, 28);
    assert_eq!(USER_SYSCALL_PROCESS_LAUNCH, 29);
    assert_eq!(USER_SYSCALL_PROCESS_STATUS, 30);
    assert_eq!(USER_SYSCALL_PROCESS_KILL, 31);
    assert_eq!(USER_SYSCALL_PROCESS_REAP, 32);
    assert_eq!(USER_SYSCALL_CREATE_DIRECTORY, 33);
    assert_eq!(USER_SYSCALL_REMOVE_PATH, 34);
    assert_eq!(USER_CONSOLE_LINE_OUTPUT, 0);
    assert_eq!(USER_CONSOLE_LINE_PROMPT, 1);
    assert_eq!(USER_CONSOLE_LINE_ERROR, 2);
    assert_eq!(USER_CONSOLE_LINE_STATUS, 3);
    assert_eq!(USER_CONSOLE_TEXT_MAX, 80);
}

#[test]
fn input_event_layout_and_constants_are_stable() {
    assert_eq!(core::mem::size_of::<UserInputEvent>(), 32);
    assert_eq!(core::mem::align_of::<UserInputEvent>(), 8);
    assert_eq!(core::mem::offset_of!(UserInputEvent, kind), 0);
    assert_eq!(core::mem::offset_of!(UserInputEvent, code), 8);
    assert_eq!(core::mem::offset_of!(UserInputEvent, value0), 16);
    assert_eq!(core::mem::offset_of!(UserInputEvent, value1), 24);
    assert_eq!(UserInputEvent::empty().kind, 0);
    assert_eq!(USER_INPUT_MASK_KEYBOARD, 1);
    assert_eq!(USER_INPUT_MASK_POINTER, 2);
    assert_eq!(USER_INPUT_MASK_ALL, 3);
    assert_eq!(USER_INPUT_KIND_KEY, 1);
    assert_eq!(USER_INPUT_KIND_POINTER_MOVE, 2);
    assert_eq!(USER_INPUT_KIND_POINTER_BUTTON, 3);
    assert_eq!(USER_KEY_CHAR, 1);
    assert_eq!(USER_KEY_ENTER, 2);
    assert_eq!(USER_KEY_BACKSPACE, 3);
    assert_eq!(USER_KEY_ESCAPE, 4);
    assert_eq!(USER_KEY_TAB, 5);
    assert_eq!(USER_KEY_ARROW_UP, 6);
    assert_eq!(USER_KEY_ARROW_DOWN, 7);
    assert_eq!(USER_KEY_ARROW_LEFT, 8);
    assert_eq!(USER_KEY_ARROW_RIGHT, 9);
    assert_eq!(USER_KEY_HOME, 10);
    assert_eq!(USER_KEY_END, 11);
    assert_eq!(USER_KEY_DELETE, 12);
    assert_eq!(USER_KEY_CANCEL, 13);
    assert_eq!(USER_POINTER_BUTTON_LEFT, 1);
    assert_eq!(USER_POINTER_BUTTON_RIGHT, 2);
    assert_eq!(USER_POINTER_BUTTON_MIDDLE, 4);
}

#[test]
fn file_stat_and_capability_constants_are_stable() {
    assert_eq!(core::mem::size_of::<UserFileStat>(), 32);
    assert_eq!(core::mem::align_of::<UserFileStat>(), 8);
    assert_eq!(core::mem::offset_of!(UserFileStat, size), 0);
    assert_eq!(core::mem::offset_of!(UserFileStat, offset), 8);
    assert_eq!(core::mem::offset_of!(UserFileStat, kind), 16);
    assert_eq!(core::mem::offset_of!(UserFileStat, rights), 24);
    assert_eq!(USER_FILE_KIND_REGULAR, 1);
    assert_eq!(USER_FILE_KIND_DIRECTORY, 2);
    assert_eq!(USER_FILE_RIGHT_READ, 1);
    assert_eq!(USER_FILE_RIGHT_WRITE, 2);
    assert_eq!(USER_FILE_RIGHT_MANAGE, 4);
    assert_eq!(USER_FILE_RIGHTS_MASK, 7);
    assert_eq!(USER_WRITABLE_PREFIX, "/USER/");
    assert_eq!(USER_ERROR_UNKNOWN_SYSCALL, u64::MAX);
    assert_eq!(USER_ERROR_INVALID_ARGUMENT, u64::MAX - 1);
    assert_eq!(USER_ERROR_UNAVAILABLE, u64::MAX - 2);
}

#[test]
fn process_header_keeps_kernel_owned_offsets() {
    assert_eq!(core::mem::size_of::<UserProcessHeader>(), 16);
    assert_eq!(core::mem::offset_of!(UserProcessHeader, token), 0);
    assert_eq!(core::mem::offset_of!(UserProcessHeader, preemptions), 8);
}

#[test]
fn working_directory_syscalls_have_distinct_numbers() {
    assert_eq!(genos_abi::USER_SYSCALL_SET_WORKING_DIRECTORY, 49);
    assert_eq!(genos_abi::USER_SYSCALL_WORKING_DIRECTORY, 50);
}

#[test]
fn stream_extension_layout_and_wire_values_are_stable() {
    use genos_abi::*;
    assert_eq!(USER_ABI_VERSION, 19);
    assert_eq!(USER_FEATURE_STREAMS, 4);
    assert_ne!(USER_FEATURES & USER_FEATURE_STREAMS, 0);
    assert_eq!(
        [
            USER_SYSCALL_STREAM_CREATE,
            USER_SYSCALL_STREAM_READ,
            USER_SYSCALL_STREAM_WRITE,
            USER_SYSCALL_STREAM_WAIT,
            USER_SYSCALL_STREAM_CANCEL,
            USER_SYSCALL_STREAM_GRANT
        ],
        [56, 57, 58, 59, 60, 61]
    );
    assert_eq!(core::mem::size_of::<UserStreamPair>(), 16);
    assert_eq!(core::mem::align_of::<UserStreamPair>(), 8);
    assert_eq!(core::mem::offset_of!(UserStreamPair, reader), 0);
    assert_eq!(core::mem::offset_of!(UserStreamPair, writer), 8);
    assert_eq!(
        UserStreamPair::empty(),
        UserStreamPair {
            reader: 0,
            writer: 0
        }
    );
    assert_eq!(
        [
            USER_STREAM_PENDING,
            USER_STREAM_READY,
            USER_STREAM_EOF,
            USER_STREAM_BROKEN_PEER,
            USER_STREAM_CLOSED
        ],
        [0, 1, 2, 3, 4]
    );
    assert_eq!(USER_ERROR_BROKEN_PEER, u64::MAX - 6);
    assert_eq!(USER_ERROR_CANCELED, u64::MAX - 7);
    assert_eq!(USER_STREAM_IO_MAX, 128);
    assert_eq!(USER_STREAM_CAPACITY, 8);
    assert_eq!(USER_STREAM_BUFFER_CAPACITY, 32);
    assert_eq!(USER_STREAM_HANDLE_CAPACITY, 4);
    assert_eq!(USER_STREAM_WAIT_MAX_TICKS, 10_000);
}

#[test]
fn pipeline_spawn_is_an_additive_noncolliding_extension() {
    use genos_abi::*;
    assert_eq!(USER_SYSCALL_PIPELINE_SPAWN, 64);
    assert_eq!(USER_SYSCALL_SPAWN_EXPLICIT, 63);
    assert_ne!(USER_SYSCALL_PIPELINE_SPAWN, USER_SYSCALL_SPAWN_EXPLICIT);
    assert_ne!(USER_SYSCALL_PIPELINE_SPAWN, USER_SYSCALL_FILE_TOOL);
    assert_eq!(USER_FEATURE_PIPELINES, 32);
    assert_eq!(USER_FEATURE_SPAWN_EXPLICIT, 16);
    assert_eq!(
        USER_FEATURES & USER_FEATURE_SPAWN_EXPLICIT,
        USER_FEATURE_SPAWN_EXPLICIT
    );
    assert_eq!(
        USER_FEATURES & USER_FEATURE_PIPELINES,
        USER_FEATURE_PIPELINES
    );
    assert_eq!(
        USER_FEATURE_PIPELINES
            & (USER_FEATURE_STREAMS | USER_FEATURE_FILE_TOOLS | USER_FEATURE_SPAWN_EXPLICIT),
        0
    );
}

#[test]
fn console_interruption_and_power_are_independently_negotiated_extensions() {
    use genos_abi::*;
    // Keep the existing console latch ABI stable as power is added.
    assert_eq!(USER_SYSCALL_CONSOLE_INTERRUPT, 65);
    assert_eq!(USER_FEATURE_CONSOLE_INTERRUPT, 64);
    assert_eq!(USER_SYSCALL_POWER, 66);
    assert_eq!(USER_FEATURE_POWER, 128);
    assert_ne!(USER_SYSCALL_CONSOLE_INTERRUPT, USER_SYSCALL_POWER);
    let features = [
        USER_FEATURE_OWNED_HEAP,
        USER_FEATURE_STORED_PROGRAMS,
        USER_FEATURE_STREAMS,
        USER_FEATURE_FILE_TOOLS,
        USER_FEATURE_SPAWN_EXPLICIT,
        USER_FEATURE_PIPELINES,
        USER_FEATURE_CONSOLE_INTERRUPT,
        USER_FEATURE_POWER,
        USER_FEATURE_CONSOLE_MODE,
        USER_FEATURE_PROCESS_QUOTA,
        USER_FEATURE_TIMED_INPUT,
        USER_FEATURE_UPTIME,
        USER_FEATURE_PROCESS_PAUSE,
        USER_FEATURE_FOREGROUND,
        USER_FEATURE_SPAWN_GRANTED,
        USER_FEATURE_DNS_ID,
        USER_FEATURE_UDP6,
        USER_FEATURE_NATIVE_LISTENER,
    ];
    let mut advertised = 0;
    for feature in features {
        assert!(feature.is_power_of_two());
        assert_eq!(advertised & feature, 0);
        assert_eq!(USER_FEATURES & feature, feature);
        advertised |= feature;
    }
    assert_eq!(USER_FEATURES, advertised);
}

#[test]
fn console_modes_preserve_existing_calls_and_use_a_distinct_feature() {
    use genos_abi::*;
    assert_eq!(USER_SYSCALL_CONSOLE_MODE, 67);
    assert_eq!(USER_FEATURE_CONSOLE_MODE, 256);
    assert_ne!(USER_SYSCALL_CONSOLE_MODE, USER_SYSCALL_POWER);
    assert_ne!(USER_SYSCALL_CONSOLE_MODE, USER_SYSCALL_CONSOLE_INTERRUPT);
    assert_eq!(USER_CONSOLE_MODE_GET, 0);
    assert_eq!(USER_CONSOLE_MODE_SET, 1);
    assert_eq!(USER_CONSOLE_MODE_ECHO, 1);
    assert_eq!(USER_CONSOLE_MODE_LITERAL, 2);
    assert_eq!(USER_CONSOLE_MODE_ECHO & USER_CONSOLE_MODE_LITERAL, 0);
}

#[test]
fn process_quota_extension_keeps_distinct_call_and_feature() {
    use genos_abi::*;
    assert_eq!(USER_SYSCALL_PROCESS_QUOTA, 68);
    assert_eq!(USER_FEATURE_PROCESS_QUOTA, 512);
    assert_eq!(USER_PROCESS_HANDLE_CAPACITY, 8);
    assert_eq!(USER_PROCESS_QUOTA_GET, 0);
    assert_eq!(USER_PROCESS_QUOTA_SET, 1);
}

#[test]
fn granted_spawn_appends_without_replacing_explicit_spawn() {
    use genos_abi::*;
    assert_eq!(USER_SYSCALL_SPAWN_EXPLICIT, 63);
    assert_eq!(USER_SYSCALL_SPAWN_GRANTED, 71);
    assert_eq!(USER_FEATURE_SPAWN_GRANTED, 16384);
    assert_eq!(USER_SYSCALL_DNS_ID, 72);
    assert_eq!(USER_FEATURE_DNS_ID, 32768);
}

#[test]
fn udp6_adds_one_connect_call_without_changing_socket_layout() {
    use genos_abi::*;
    assert_eq!(USER_SYSCALL_SOCKET_CONNECT6, 73);
    assert_eq!(USER_FEATURE_UDP6, 65536);
    assert_eq!(USER_FEATURE_NATIVE_LISTENER, 131072);
    assert_eq!(USER_SOCKET_PROTOCOL_UDP6, 6);
    assert_eq!(core::mem::size_of::<UserSocketStatus>(), 40);
}
