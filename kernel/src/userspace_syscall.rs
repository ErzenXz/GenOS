//! Active-process syscall action adapter. Pure ABI decoding lives in syscall;
//! this boundary checks the captured frame/root and publishes owned events only.
use super::*;
use genos_abi::USER_FILE_WRITE_MAX;

// Keep the complete context/event construction off unrelated syscalls' debug
// stack frames. Only the shallow scalar mode path pays for these temporaries.
#[inline(never)]
fn capture_console_mode(
    frame: &mut UserContext,
    process: &mut UserProcess,
    handle: u64,
    operation: u64,
    mode: u64,
) -> u64 {
    frame.rax = 0;
    process.context = *frame;
    process.event = ProcessEvent::ConsoleMode {
        handle,
        operation,
        mode,
    };
    1
}

// Quota calls are scalar and shallow. Keep their context/event temporaries off
// the shared debug dispatcher frame used by nested network and device paths.
#[inline(never)]
fn capture_process_quota(
    frame: &mut UserContext,
    process: &mut UserProcess,
    supervisor: u64,
    operation: u64,
    limit: u64,
) -> u64 {
    if !syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor) {
        frame.rax = genos_abi::USER_ERROR_INVALID_ARGUMENT;
        return 0;
    }
    frame.rax = 0;
    process.context = *frame;
    process.event = ProcessEvent::ProcessQuota {
        supervisor,
        operation,
        limit,
    };
    1
}

pub(super) fn dispatch_syscall(frame: &mut UserContext, process: &mut UserProcess) -> u64 {
    if !valid_user_frame(frame, process) {
        crate::serial::println("USER_RETURN_REJECTED origin=user policy=terminate");
        terminate_process_fault(process, 13, 0, frame.rip, 0);
        crate::serial::trace::println("USER_CONTEXT_INVALID");
        return 1;
    }
    if !CONTEXT_PASSED.swap(true, Ordering::AcqRel) {
        crate::serial::trace::println("USER_CONTEXT_OK");
    }

    let number = frame.rax;
    let args = [
        frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9,
    ];
    if !process.profile.allows_syscall(number) {
        frame.rax = genos_abi::USER_ERROR_INVALID_ARGUMENT;
        return 0;
    }
    match syscall::dispatch(number, args) {
        Ok(
            action @ (SyscallAction::StreamCreate { .. }
            | SyscallAction::StreamRead { .. }
            | SyscallAction::StreamWrite { .. }
            | SyscallAction::StreamWait { .. }
            | SyscallAction::StreamCancel { .. }
            | SyscallAction::StreamGrant { .. }),
        ) => {
            process.context = *frame;
            process.event = ProcessEvent::Stream(action);
            1
        }
        Ok(operation @ (SyscallAction::HeapMap { .. } | SyscallAction::HeapUnmap { .. })) => {
            process.context = *frame;
            process.pending_heap = Some(operation);
            process.event = ProcessEvent::Yield;
            1
        }
        Ok(SyscallAction::DnsId) => {
            process.dns_sequence = process.dns_sequence.wrapping_add(1);
            frame.rax =
                network::protocol_id(kernel::entropy::word(), u32::from(process.dns_sequence))
                    .map_or(genos_abi::USER_ERROR_UNAVAILABLE, |id| u64::from(id as u16));
            0
        }
        Ok(SyscallAction::Uptime) => {
            frame.rax = crate::interrupts::ticks() / USER_TIMER_HZ;
            0
        }
        Ok(SyscallAction::Return(value)) => {
            if number == syscall::SYSCALL_PING && value == syscall::PING_REPLY {
                let count = PING_COUNT.record();
                if count == PROCESS_COUNT as u64 {
                    crate::serial::trace::println("USER_SYSCALL_OK");
                }
            }
            if number == syscall::SYSCALL_ABI_VERSION && value == syscall::USER_ABI_VERSION {
                process.preemption_armed = true;
                let count = ABI_COUNT.record();
                if count == PROCESS_COUNT as u64 {
                    crate::serial::trace::println("USER_ABI_OK");
                }
            }
            frame.rax = value;
            0
        }
        Ok(SyscallAction::Yield) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::Yield;
            process.yields = process.yields.saturating_add(1);
            crate::serial::trace::print("USER_YIELD pid=");
            crate::serial::trace::print_u64(process.pid as u64);
            crate::serial::trace::println("");
            1
        }
        Ok(SyscallAction::Report { address, length }) => {
            if let Some(value) = copy_user_u64(process, address, length) {
                process.report = value;
                frame.rax = value;
                let count = REPORT_COUNT.record();
                if count == u64::from(HEALTHY_PROCESS_COUNT) {
                    crate::serial::trace::println("USER_COPY_OK");
                }
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            }
            0
        }
        Ok(SyscallAction::Write { address, length }) => {
            if let Some(text) = copy_user_text(process, address, length) {
                process.output = text;
                process.output_pending = true;
                frame.rax = length;
                let count = WRITE_COUNT.record();
                crate::serial::trace::print("USER_OUTPUT pid=");
                crate::serial::trace::print_u64(process.pid as u64);
                crate::serial::trace::print(" text=");
                crate::serial::trace::println(text.as_str());
                if count == u64::from(HEALTHY_PROCESS_COUNT) {
                    crate::serial::trace::println("USER_OUTPUT_OK");
                }
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            }
            0
        }
        Ok(SyscallAction::Sleep { ticks }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::Sleep(ticks);
            1
        }
        Ok(SyscallAction::WaitChild { pid }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::WaitChild(pid);
            1
        }
        Ok(SyscallAction::SystemInfo { address, length }) => {
            let info = UserSystemInfo {
                abi_version: USER_ABI_VERSION,
                page_size: paging::PAGE_SIZE,
                timer_hz: USER_TIMER_HZ,
                // `message_capacity` keeps its ABI 8 value; it now reports the
                // depth of one endpoint queue.
                message_capacity: ENDPOINT_QUEUE_CAPACITY as u64,
                max_file_read: USER_FILE_READ_MAX as u64,
                file_handle_capacity: USER_FILE_HANDLE_CAPACITY,
                max_file_write: USER_FILE_WRITE_MAX as u64,
                input_event_size: core::mem::size_of::<UserInputEvent>() as u64,
                input_mask: USER_INPUT_MASK_ALL,
                endpoint_handle_capacity: USER_ENDPOINT_HANDLE_CAPACITY,
                channel_message_size: USER_CHANNEL_MESSAGE_SIZE,
                directory_entry_size: core::mem::size_of::<UserDirectoryEntry>() as u64,
                max_path_length: USER_PATH_MAX as u64,
                process_status_size: core::mem::size_of::<UserProcessStatus>() as u64,
                process_handle_capacity: USER_PROCESS_HANDLE_CAPACITY,
                image_layout_version: USER_IMAGE_LAYOUT_VERSION,
                executable_page_capacity: USER_EXECUTABLE_PAGE_CAPACITY,
                socket_handle_capacity: USER_SOCKET_HANDLE_CAPACITY,
                socket_buffer_capacity: USER_SOCKET_BUFFER_CAPACITY,
                socket_status_size: core::mem::size_of::<UserSocketStatus>() as u64,
            };
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    core::ptr::addr_of!(info).cast::<u8>(),
                    core::mem::size_of::<UserSystemInfo>(),
                )
            };
            if length as usize == bytes.len() && copy_to_user_data(process, address, bytes) {
                frame.rax = length;
                if !COPY_OUT_PASSED.swap(true, Ordering::AcqRel) {
                    crate::serial::trace::println("USER_COPY_OUT_OK");
                }
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            }
            0
        }
        Ok(SyscallAction::SetWorkingDirectory { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SetWorkingDirectory(handle);
            1
        }
        Ok(SyscallAction::WorkingDirectory {
            output_address,
            output_capacity,
        }) => {
            if valid_user_data_buffer(process, output_address, output_capacity) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::WorkingDirectory {
                    address: output_address,
                    capacity: output_capacity,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ReadFile {
            path_address,
            path_length,
            output_address,
            output_capacity,
        }) => {
            let path = copy_user_path(process, path_address, path_length);
            if let Some(path) =
                path.filter(|_| valid_user_data_buffer(process, output_address, output_capacity))
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ReadFile {
                    path,
                    address: output_address,
                    capacity: output_capacity,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::OpenFile {
            path_address,
            path_length,
        }) => {
            if let Some(path) = copy_user_path(process, path_address, path_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::OpenFile {
                    path,
                    rights: USER_FILE_RIGHT_READ,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ReadHandle {
            handle,
            output_address,
            output_capacity,
        }) => {
            if output_capacity == 0
                || valid_user_data_buffer(process, output_address, output_capacity)
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ReadHandle {
                    handle,
                    address: output_address,
                    capacity: output_capacity,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::StatHandle {
            handle,
            output_address,
            output_length,
        }) => {
            if valid_user_data_buffer(process, output_address, output_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::StatHandle {
                    handle,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::CloseHandle { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::CloseHandle(handle);
            1
        }
        Ok(SyscallAction::OpenFileWithRights {
            path_address,
            path_length,
            rights,
        }) => {
            if let Some(path) = copy_user_path(process, path_address, path_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::OpenFile { path, rights };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::WriteHandle {
            handle,
            input_address,
            input_length,
        }) => {
            let data = if input_length == 0 {
                Some(FileWriteBuffer::empty())
            } else {
                copy_user_bytes(process, input_address, input_length)
            };
            if let Some(data) = data {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::WriteHandle { handle, data };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::FileTool {
            operation,
            source_address,
            source_length,
            argument_address,
            argument_length,
            line,
        }) => {
            let source = copy_user_bytes(process, source_address, source_length);
            let argument = if argument_length == 0 {
                Some(FileWriteBuffer::empty())
            } else {
                copy_user_bytes(process, argument_address, argument_length)
            };
            let command = source.zip(argument).and_then(|(source, argument)| {
                kernel::file_tool_command::Command::from_bytes(
                    operation,
                    source.as_slice(),
                    argument.as_slice(),
                    line,
                )
            });
            if let Some(command) = command {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::FileTool(command);
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::TruncateHandle { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::TruncateHandle { handle };
            1
        }
        Ok(SyscallAction::CreateDirectory {
            parent,
            name_address,
            name_length,
        }) => {
            if let Some(name) = copy_user_name(process, name_address, name_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::CreateDirectory { parent, name };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::RemovePath {
            parent,
            name_address,
            name_length,
        }) => {
            if let Some(name) = copy_user_name(process, name_address, name_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::RemovePath { parent, name };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::NetworkConfig {
            output_address,
            output_length,
        }) => {
            let result = network::config().filter(|_| {
                output_length as usize == core::mem::size_of::<UserNetworkConfig>()
                    && valid_user_data_buffer(process, output_address, output_length)
            });
            frame.rax = result
                .filter(|config| {
                    let bytes = unsafe {
                        core::slice::from_raw_parts(
                            core::ptr::from_ref(config).cast::<u8>(),
                            core::mem::size_of::<UserNetworkConfig>(),
                        )
                    };
                    copy_to_user_data(process, output_address, bytes)
                })
                .map(|_| output_length)
                .unwrap_or_else(|| syscall::error_code(syscall::SyscallError::Unavailable));
            0
        }
        Ok(SyscallAction::UdpExchange {
            target,
            port,
            input_address,
            input_length,
            output_address,
            output_capacity,
        }) => {
            frame.rax = complete_network_exchange(
                process,
                false,
                target,
                port,
                input_address,
                input_length,
                output_address,
                output_capacity,
            );
            0
        }
        Ok(SyscallAction::TcpExchange {
            target,
            port,
            input_address,
            input_length,
            output_address,
            output_capacity,
        }) => {
            frame.rax = complete_network_exchange(
                process,
                true,
                target,
                port,
                input_address,
                input_length,
                output_address,
                output_capacity,
            );
            0
        }
        Ok(SyscallAction::SocketOpen { protocol }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketOpen { protocol };
            1
        }
        Ok(SyscallAction::SocketConnect {
            handle,
            target,
            port,
        }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketConnect {
                handle,
                target,
                port,
            };
            1
        }
        Ok(SyscallAction::SocketConnect6 {
            handle,
            target,
            port,
        }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketConnect6 {
                handle,
                target,
                port,
            };
            1
        }
        Ok(SyscallAction::SocketBind { handle, port }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketBind { handle, port };
            1
        }
        Ok(SyscallAction::SocketListen { handle, backlog }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketListen { handle, backlog };
            1
        }
        Ok(SyscallAction::SocketAccept { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketAccept { handle };
            1
        }
        Ok(SyscallAction::SocketSend {
            handle,
            input_address,
            input_length,
        }) => {
            if let Some(data) = copy_user_bytes(process, input_address, input_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::SocketSend { handle, data };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::SocketReceive {
            handle,
            output_address,
            output_capacity,
        }) => {
            if valid_user_data_buffer(process, output_address, output_capacity) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::SocketReceive {
                    handle,
                    address: output_address,
                    capacity: output_capacity,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::SocketStatus {
            handle,
            output_address,
            output_length,
        }) => {
            if valid_user_data_buffer(process, output_address, output_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::SocketStatus {
                    handle,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::SocketWait {
            handle,
            readiness,
            timeout_ticks,
        }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketWait {
                handle,
                readiness,
                timeout_ticks,
            };
            1
        }
        Ok(SyscallAction::SocketShutdown { handle, direction }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketShutdown { handle, direction };
            1
        }
        Ok(SyscallAction::SocketClose { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SocketClose(handle);
            1
        }
        Ok(SyscallAction::WaitInput {
            output_address,
            output_length,
            mask,
            timed,
        }) => {
            if output_length as usize == core::mem::size_of::<UserInputEvent>()
                && valid_user_data_buffer(process, output_address, output_length)
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::WaitInput {
                    address: output_address,
                    length: output_length,
                    mask,
                    timed,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::CreateEndpoint) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::CreateEndpoint;
            1
        }
        Ok(SyscallAction::ConnectEndpoint { pid }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::ConnectEndpoint(pid);
            1
        }
        Ok(SyscallAction::SendEndpoint { handle, value }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::SendEndpoint { handle, value };
            1
        }
        Ok(SyscallAction::ReceiveEndpoint {
            handle,
            output_address,
            output_length,
        }) => {
            if output_length == USER_CHANNEL_MESSAGE_SIZE
                && valid_user_data_buffer(process, output_address, output_length)
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ReceiveEndpoint {
                    handle,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::CloseEndpoint { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::CloseEndpoint(handle);
            1
        }
        Ok(SyscallAction::ConsoleWrite {
            handle,
            address,
            length,
            kind,
        }) => {
            if syscall::console_capability_valid(process.console_handle, handle) {
                if let (Some(text), Some(kind)) = (
                    copy_user_text(process, address, length),
                    console_line_kind(kind),
                ) {
                    frame.rax = 0;
                    process.context = *frame;
                    process.event = ProcessEvent::ConsoleWrite { handle, text, kind };
                    return 1;
                }
            }
            frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            0
        }
        Ok(SyscallAction::ConsoleSetInput {
            handle,
            address,
            length,
        }) => {
            let text = if length == 0 {
                Some(FixedText::empty())
            } else {
                copy_user_text(process, address, length)
            };
            if syscall::console_capability_valid(process.console_handle, handle) {
                if let Some(text) = text {
                    frame.rax = 0;
                    process.context = *frame;
                    process.event = ProcessEvent::ConsoleSetInput { handle, text };
                    return 1;
                }
            }
            frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            0
        }
        Ok(SyscallAction::ConsoleMode {
            handle,
            operation,
            mode,
        }) => capture_console_mode(frame, process, handle, operation, mode),
        Ok(SyscallAction::ConsoleInterrupt { handle, operation }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::ConsoleInterrupt { handle, operation };
            1
        }
        Ok(SyscallAction::Power { supervisor, action }) => {
            if process.console_handle != 0
                && syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor)
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::Power { supervisor, action };
                1
            } else {
                frame.rax = genos_abi::USER_ERROR_INVALID_ARGUMENT;
                0
            }
        }
        Ok(SyscallAction::ConsoleClear { handle }) => {
            if syscall::console_capability_valid(process.console_handle, handle) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ConsoleClear(handle);
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ReadDirectory {
            handle,
            cursor,
            output_address,
            output_length,
        }) => {
            if valid_user_data_buffer(process, output_address, output_length)
                && output_length as usize == core::mem::size_of::<UserDirectoryEntry>()
            {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ReadDirectory {
                    handle,
                    cursor,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ExecutableOpen {
            name_address,
            name_length,
        }) => {
            if let Some(name) = copy_program_text(process, name_address, name_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ExecutableOpen(name);
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::SpawnGranted {
            supervisor,
            address,
            file,
            writable,
        }) => match spawn::copy_request(
            process,
            supervisor,
            address,
            spawn::Grants { file, writable },
        ) {
            Ok(()) => {
                frame.rax = 0;
                process.context = *frame;
                1
            }
            Err(code) => {
                frame.rax = code;
                0
            }
        },
        Ok(SyscallAction::SpawnExplicit {
            supervisor,
            address,
            length: _,
        }) => match spawn::copy_request(process, supervisor, address, spawn::Grants::default()) {
            Ok(()) => {
                frame.rax = 0;
                process.context = *frame;
                1
            }
            Err(code) => {
                frame.rax = code;
                0
            }
        },
        Ok(SyscallAction::PipelineSpawn {
            supervisor,
            executable,
            argument_address,
            argument_length,
            reader,
            writer,
        }) => {
            if syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor) {
                if let Some(argument) =
                    copy_program_text(process, argument_address, argument_length)
                {
                    frame.rax = 0;
                    process.context = *frame;
                    process.event = ProcessEvent::NativeSpawn {
                        supervisor,
                        executable,
                        argument,
                        stdio: Some([reader, writer]),
                    };
                    return 1;
                }
            }
            frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            0
        }
        Ok(SyscallAction::NativeSpawn {
            supervisor,
            executable,
            argument_address,
            argument_length,
        }) => {
            if syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor) {
                if let Some(argument) =
                    copy_program_text(process, argument_address, argument_length)
                {
                    frame.rax = 0;
                    process.context = *frame;
                    process.event = ProcessEvent::NativeSpawn {
                        supervisor,
                        executable,
                        argument,
                        stdio: None,
                    };
                    return 1;
                }
            }
            frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            0
        }
        Ok(SyscallAction::ProcessQuota {
            supervisor,
            operation,
            limit,
        }) => capture_process_quota(frame, process, supervisor, operation, limit),
        Ok(SyscallAction::ProcessLaunch {
            supervisor,
            image,
            mode,
        }) => {
            if syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ProcessLaunch {
                    supervisor,
                    image,
                    mode,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ProcessStatus {
            handle,
            output_address,
            output_length,
        }) => {
            if valid_user_data_buffer(process, output_address, output_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ProcessStatus {
                    handle,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::ProcessPause { handle, paused }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::ProcessPause { handle, paused };
            1
        }
        Ok(SyscallAction::ProcessKill { handle }) => {
            frame.rax = 0;
            process.context = *frame;
            process.event = ProcessEvent::ProcessKill { handle };
            1
        }
        Ok(SyscallAction::ProcessReap {
            handle,
            output_address,
            output_length,
        }) => {
            if valid_user_data_buffer(process, output_address, output_length) {
                frame.rax = 0;
                process.context = *frame;
                process.event = ProcessEvent::ProcessReap {
                    handle,
                    address: output_address,
                    length: output_length,
                };
                1
            } else {
                frame.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
                0
            }
        }
        Ok(SyscallAction::Exit(code)) => {
            process.event = ProcessEvent::Exit;
            process.exit_code = code;
            process.completed = true;
            process.completion_order = COMPLETION_SEQUENCE.fetch_add(1, Ordering::AcqRel) + 1;
            crate::serial::trace::print("USER_EXIT pid=");
            crate::serial::trace::print_u64(process.pid as u64);
            crate::serial::trace::print(" code=");
            crate::serial::trace::print_u64(code as u64);
            crate::serial::trace::println("");
            1
        }
        // The legacy direct-PID actions stay reserved in the shared ABI but are
        // no longer reachable: `dispatch` rejects their syscall numbers.
        Ok(SyscallAction::Send { .. }) | Ok(SyscallAction::Receive) => {
            frame.rax = syscall::error_code(syscall::SyscallError::UnknownNumber);
            0
        }
        Err(error) => {
            frame.rax = syscall::error_code(error);
            0
        }
    }
}
