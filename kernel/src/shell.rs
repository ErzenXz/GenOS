// The serial terminal is active; older framebuffer-shell helpers remain compiled until ROADMAP F4.

use genos_abi::BootInfo;
use kernel::{
    display::{DisplayManager, FixedText, LineKind},
    input::{InputEvent, KeyEvent},
    recovery::{self, RecoveryCommand},
    serial_keys::SerialKeys,
    serial_prompt::{InputEcho, SerialPrompt},
};

use crate::{
    arch, input_hw, interrupts, memory, rtc,
    runtime::{RuntimeCoordinator, RuntimeEvent},
    serial, userspace,
};

pub fn run_terminal(_boot_info: &'static BootInfo, mut runtime: RuntimeCoordinator) -> ! {
    let mut last_tick = interrupts::ticks();
    let mut irq_tick_marker_sent = false;
    let mut terminal_idle_marker_sent = false;
    let mut awaiting_command_completion = false;
    let mut last_was_cr = false;
    let mut serial_rx_marker_sent = false;
    let mut initial_prompt_sent = cfg!(feature = "validation-boot");
    let mut prompt = SerialPrompt::new();
    let mut decoder = SerialKeys::new();
    let mut previous_mode = runtime.console_mode();
    let mut previous_delegate = None;
    let mut announced = None;
    serial::println("");
    if initial_prompt_sent {
        serial::print("genos> ");
        prompt.activate();
    }

    loop {
        #[cfg(feature = "performance-metrics")]
        let started = arch::timestamp_cycles();
        let tick = interrupts::poll_fallback_tick();
        let mut handled_event = false;

        let mode = runtime.console_mode();
        let echo = mode & genos_abi::USER_CONSOLE_MODE_ECHO != 0;
        let literal = mode & genos_abi::USER_CONSOLE_MODE_LITERAL != 0;
        let interrupt_armed = runtime.console_interrupt_armed();
        let delegate = interrupt_armed.then(|| runtime.console_waiter()).flatten();
        // Announce only a parked destination. A worker's own write can be
        // preempted before WAIT_INPUT, causing a fast reply to be discarded.
        if !interrupt_armed {
            announced = None;
        } else if delegate.is_some() && delegate != announced {
            serial::println("pipeline key ready");
            announced = delegate;
        }
        if mode != previous_mode || delegate != previous_delegate {
            previous_delegate = delegate;
            // An old partial escape or CR must not survive a mode change or
            // owner retirement into a new owner's input interpretation.
            decoder = SerialKeys::new();
            last_was_cr = false;
            previous_mode = mode;
        }
        if runtime.console_process_active() && (runtime.console_input_ready() || interrupt_armed) {
            // During a command only an actual Ctrl-C byte interrupts. Decoder
            // Cancel also means incomplete Escape/paste overflow at a prompt;
            // those must not acquire whole-pipeline cancellation authority.
            let discard = interrupt_armed && delegate.is_none();
            let mut key = if discard || literal {
                decoder = SerialKeys::new();
                None
            } else {
                decoder
                    .expire(tick)
                    .filter(|key| !interrupt_armed || *key != KeyEvent::Cancel)
            };
            if key.is_none() {
                for _ in 0..16 {
                    let Some(byte) = serial::read_byte() else {
                        break;
                    };
                    if !serial_rx_marker_sent {
                        serial::trace::println("SERIAL_RX_OK");
                        serial_rx_marker_sent = true;
                    }
                    if interrupt_armed {
                        if byte == 3 {
                            key = Some(KeyEvent::Cancel);
                            break;
                        }
                        if discard {
                            continue;
                        }
                    }
                    if literal {
                        key = Some(KeyEvent::Char(byte));
                        break;
                    }
                    if byte == b'\n' && last_was_cr {
                        last_was_cr = false;
                        continue;
                    }
                    last_was_cr = byte == b'\r';
                    key = decoder.feed(byte, tick);
                    if interrupt_armed && key == Some(KeyEvent::Cancel) {
                        key = None;
                    }
                    if key.is_some() {
                        break;
                    }
                }
            }
            if let Some(key) = key {
                if interrupt_armed {
                    if key == KeyEvent::Cancel {
                        serial::println("^C");
                    } else if echo {
                        if let KeyEvent::Char(byte @ b' '..=b'~') = key {
                            serial::echo_byte(byte);
                        }
                    }
                } else if literal {
                    // Literal control bytes are delivered intact, never executed
                    // as terminal escape sequences by the local echo backend.
                    if let KeyEvent::Char(byte @ b' '..=b'~') = key {
                        if echo {
                            serial::echo_byte(byte);
                        }
                    }
                } else {
                    match key {
                        KeyEvent::Enter => {
                            if echo {
                                serial::println("");
                            }
                            awaiting_command_completion = true;
                            prompt.finish_command();
                        }
                        KeyEvent::Cancel => {
                            if echo {
                                serial::println("^C");
                            }
                            awaiting_command_completion = true;
                            prompt.finish_command();
                        }
                        _ => match prompt.note_key(key) {
                            InputEcho::None | InputEcho::Redraw => {}
                            InputEcho::Char(byte) if echo => serial::echo_byte(byte),
                            InputEcho::EraseLast if echo => serial::print("\x08 \x08"),
                            _ => {}
                        },
                    }
                }
                handled_event = true;
                runtime.record_input_activity(tick);
                match runtime.deliver_console_input(InputEvent::Key(key)) {
                    Ok(Some(update)) => write_terminal_update(
                        update,
                        &mut prompt,
                        runtime.console_mode() & genos_abi::USER_CONSOLE_MODE_ECHO != 0,
                    ),
                    Ok(None) => {}
                    Err(_) => serial::println("terminal input delivery failed"),
                }
            }
        }

        let dispatched = tick != last_tick || handled_event;
        if dispatched {
            // A delivered key has already woken its owning process. Dispatch
            // it now rather than imposing another 100-Hz tick per input byte.
            // Use the same actual tick: input never advances timer deadlines.
            // One event per 100-Hz tick throttled a three-child byte pipeline
            // even when peers were ready. Consume at most four batches, with
            // ordinary completion/round-robin handling between each dispatch.
            kernel::scheduler::ready_burst(|| {
                let batch = runtime.advance(tick);
                let progress = batch.iter().next().is_some();
                for event in batch.iter() {
                    match event {
                        RuntimeEvent::Process(update) => {
                            if update.task_id == crate::runtime::SHELL_TASK_ID
                                && matches!(
                                    update.state,
                                    userspace::ManagedState::Exited
                                        | userspace::ManagedState::Faulted
                                        | userspace::ManagedState::Killed
                                )
                            {
                                prompt = SerialPrompt::new();
                                decoder = SerialKeys::new();
                                last_was_cr = false;
                                awaiting_command_completion = true;
                            }
                            write_terminal_update(
                                update,
                                &mut prompt,
                                runtime.console_mode() & genos_abi::USER_CONSOLE_MODE_ECHO != 0,
                            );
                        }
                        RuntimeEvent::Error(_) => serial::println("userspace lifecycle error"),
                    }
                }
                progress
            });
            last_tick = tick;
        }

        if let Some(action) = runtime.take_power_request() {
            run_guest_power(&mut runtime, action);
        }

        let prompt_mode = !runtime.console_interrupt_armed()
            && runtime.console_mode() & genos_abi::USER_CONSOLE_MODE_LITERAL == 0;
        if !initial_prompt_sent && prompt_mode && runtime.console_input_ready() {
            // This is emitted only after the real Ring 3 shell has written its
            // banner and armed the existing input capability through syscalls.
            if !cfg!(feature = "validation-boot") {
                serial::print("\x1b[?2004h\n");
                serial::println("NORMAL_SHELL_READY");
            }
            serial::print("genos> ");
            prompt.activate();
            initial_prompt_sent = true;
            awaiting_command_completion = false;
        }
        if awaiting_command_completion && prompt_mode && runtime.console_input_ready() {
            serial::print("genos> ");
            prompt.activate();
            awaiting_command_completion = false;
        }
        if !irq_tick_marker_sent && tick >= 100 {
            serial::trace::println("IRQ_TICK_OK");
            irq_tick_marker_sent = true;
        }
        if !terminal_idle_marker_sent && tick >= 140 {
            serial::trace::println("TERMINAL_IDLE_OK");
            terminal_idle_marker_sent = true;
        }
        if !runtime.console_process_active() {
            serial::print("\x1b[?2004l\n");
            run_serial_recovery(&mut runtime);
        }

        runtime.finish_iteration(handled_event, tick);
        #[cfg(feature = "performance-metrics")]
        crate::performance::finish_terminal_iteration(dispatched, started);
        core::hint::spin_loop();
    }
}

fn run_guest_power(runtime: &mut RuntimeCoordinator, action: kernel::syscall::PowerAction) -> ! {
    let reboot = action == kernel::syscall::PowerAction::Reboot;
    serial::println(if reboot {
        "POWER_REQUEST action=reboot"
    } else {
        "POWER_REQUEST action=shutdown"
    });
    if runtime.stop_for_power() {
        serial::println(if reboot {
            "POWER_PLATFORM_REQUEST action=reboot"
        } else {
            "POWER_PLATFORM_REQUEST action=shutdown"
        });
        serial::println(match crate::power_platform::request(reboot) {
            kernel::power::Failure::Unsupported => "POWER_PLATFORM_UNSUPPORTED policy=recovery",
            kernel::power::Failure::DidNotStop => "POWER_PLATFORM_TIMEOUT policy=recovery",
        });
    }
    // Failed drains and unsupported/unresponsive platforms preserve inspection.
    // There is no power retry, force operation, new shell or renewed runtime
    // write authority. Explicit one-use recovery grants remain available.
    run_serial_recovery(runtime)
}

fn run_serial_recovery(runtime: &mut RuntimeCoordinator) -> ! {
    use kernel::recovery_console::RecoveryConsole;

    runtime.stop_services();
    // Irreversible handoff: no further runtime dispatch. Recovery writes require
    // a fresh one-use local-console grant admitted by the independent parser.
    // The fresh decoder cannot inherit partial normal-shell input/history.
    // Single irreversible handoff. Keep the volume-sized buffer off the stack.
    static CONSOLE: kernel::scoped_cell::ScopedCell<
        RecoveryConsole<{ kernel::recovery_console::MAX_TRANSFER }>,
    > = kernel::scoped_cell::ScopedCell::new(RecoveryConsole::with_capacity());
    CONSOLE
        .try_with(|console| recovery_loop(runtime, console))
        .expect("exclusive recovery console")
}

fn recovery_loop(
    runtime: &mut RuntimeCoordinator,
    console: &mut kernel::recovery_console::RecoveryConsole<
        { kernel::recovery_console::MAX_TRANSFER },
    >,
) -> ! {
    use kernel::recovery_console::InputEcho;
    serial::println("RECOVERY_CONSOLE_READY");
    serial::println("read-only mounted RAM view; type help");
    serial::print("recovery> ");
    loop {
        let tick = interrupts::poll_fallback_tick();
        let expired = console.expire(tick, serial::println_data);
        if expired == InputEcho::Prompt {
            serial::print("recovery> ");
        }
        for _ in 0..16 {
            let Some(byte) = serial::read_byte() else {
                break;
            };
            match console.feed(byte, tick, runtime.vfs(), serial::println_data) {
                InputEcho::None => {}
                InputEcho::Char(byte) => serial::echo_byte(byte),
                InputEcho::Erase => serial::print("\x08 \x08"),
                InputEcho::Prompt => serial::print("recovery> "),
                InputEcho::Recovery(request) => {
                    use crate::storage::RecoveryOutcome;
                    use kernel::recovery_console::RecoveryRequest;
                    let outcome = match request {
                        RecoveryRequest::Backup => {
                            if console.prepare_backup(|out| runtime.recovery_backup(out)) {
                                console.emit_backup(serial::println_data);
                            } else {
                                serial::println("recovery backup unavailable; prior view retained");
                            }
                            None
                        }
                        RecoveryRequest::Restore => {
                            Some(runtime.recovery_restore(console.snapshot()))
                        }
                        RecoveryRequest::Repair => Some(runtime.recovery_repair()),
                    };
                    console.finish_transfer();
                    if let Some(outcome) = outcome {
                        match outcome {
                            RecoveryOutcome::Restored { generation } | RecoveryOutcome::Repaired { generation } => {
                                console.mounted_read_only();
                                serial::print(if matches!(outcome, RecoveryOutcome::Restored { .. }) { "RECOVERY_RESTORE_OK generation=" } else { "RECOVERY_REPAIR_OK generation=" });
                                serial::print_u64(generation);
                                serial::println("");
                            }
                            outcome => serial::println(match outcome {
                                RecoveryOutcome::Unavailable => "recovery write unavailable; prior view retained",
                                RecoveryOutcome::ReadOnly => "recovery write denied: readonly media; prior view retained",
                                RecoveryOutcome::InvalidSnapshot => "recovery write invalid snapshot; prior view retained",
                                RecoveryOutcome::IoFailure => "recovery write I/O failure; prior view retained",
                                RecoveryOutcome::NamespaceFull => "recovery write namespace full; prior view retained",
                                RecoveryOutcome::GenerationExhausted => "recovery write generation exhausted; prior view retained",
                                RecoveryOutcome::Failed(crate::storage::CommitFailure::Unknown) => "recovery write failed outcome=unknown; prior view retained",
                                RecoveryOutcome::Failed(crate::storage::CommitFailure::NotPublished) => "recovery write failed outcome=not-published; prior view retained",
                                _ => unreachable!(),
                            }),
                        }
                    }
                    serial::print("recovery> ");
                }
                InputEcho::MountReadOnly => {
                    use crate::storage::ReadOnlyRemountOutcome;
                    match runtime.recovery_mount_read_only() {
                        ReadOnlyRemountOutcome::Mounted { generation } => {
                            console.mounted_read_only();
                            serial::print("RECOVERY_MOUNT_READONLY_OK generation=");
                            serial::print_u64(generation);
                            serial::println("");
                        }
                        outcome => serial::println(match outcome {
                            ReadOnlyRemountOutcome::Unavailable => {
                                "recovery mount unavailable; prior view retained"
                            }
                            ReadOnlyRemountOutcome::InvalidSnapshot => {
                                "recovery mount invalid snapshot; prior view retained"
                            }
                            ReadOnlyRemountOutcome::IoFailure => {
                                "recovery mount I/O failure; prior view retained"
                            }
                            ReadOnlyRemountOutcome::NamespaceFull => {
                                "recovery mount namespace full; prior view retained"
                            }
                            ReadOnlyRemountOutcome::Mounted { .. } => unreachable!(),
                        }),
                    }
                    serial::print("recovery> ");
                }
            }
        }
        core::hint::spin_loop();
    }
}

fn write_terminal_update(update: userspace::ProcessUpdate, prompt: &mut SerialPrompt, echo: bool) {
    let redraw_input = if let Some(userspace::ConsoleUpdate::SetInput(text)) = update.console {
        prompt.set_input(text)
    } else {
        false
    };
    let process_output = !update.output.is_empty() && !cfg!(feature = "validation-boot");
    let console_output = matches!(update.console,
        Some(userspace::ConsoleUpdate::Write { kind, .. })
            if kind != LineKind::Prompt || cfg!(feature = "validation-boot"));
    let redraw_background = !cfg!(feature = "validation-boot")
        && (process_output || console_output)
        && prompt.pending_line().is_some();
    if redraw_background {
        serial::print("\r\x1b[2K");
    }
    if process_output {
        serial::println_data(update.output.as_str());
    }
    match update.console {
        Some(userspace::ConsoleUpdate::Write { kind, text }) => {
            // Serial input was already echoed at the prompt. The validation
            // transcript keeps its historical explicit command record.
            if kind != LineKind::Prompt || cfg!(feature = "validation-boot") {
                serial::println_data(text.as_str());
            }
        }
        Some(userspace::ConsoleUpdate::Clear) => serial::println("\x1b[2J\x1b[H"),
        _ => {}
    }
    if redraw_background {
        draw_terminal_prompt(prompt, false, echo);
    } else if redraw_input && echo && !cfg!(feature = "validation-boot") {
        draw_terminal_prompt(prompt, true, echo);
    }
}

fn draw_terminal_prompt(prompt: &SerialPrompt, clear_line: bool, echo: bool) {
    if let Some(line) = prompt.pending_line() {
        if clear_line {
            serial::print("\r\x1b[2K");
        }
        serial::print("genos> ");
        if echo {
            serial::print(line);
        }
        let left = if echo {
            line.len().saturating_sub(prompt.cursor())
        } else {
            0
        };
        if left != 0 {
            serial::print("\x1b[");
            serial::print_u64(left as u64);
            serial::print("D");
        }
    }
}

#[allow(dead_code)]
pub fn run(
    mut display: DisplayManager<'_>,
    boot_info: &'static BootInfo,
    mut runtime: RuntimeCoordinator,
) -> ! {
    let mut last_tick = interrupts::ticks();
    let mut last_clock_second = 255u8;
    let mut irq_tick_marker_sent = false;
    let mut display_idle_marker_sent = false;
    let mut recovery_announced = false;

    loop {
        input_hw::poll();
        let tick = interrupts::poll_fallback_tick();
        let mut handled_event = false;
        let irq_stats = interrupts::stats();

        display.sync_stats(
            input_hw::mouse_state(),
            input_hw::event_depth(),
            runtime.vfs().count(),
            irq_stats.ticks,
        );
        display.refresh_stats_if_due(tick);
        display.animate_if_due(tick);

        if !runtime.console_process_active() && !recovery_announced {
            display.push_line(
                LineKind::Error,
                "SHELL.ELF is not live; emergency recovery console active",
            );
            display.push_line(
                LineKind::Status,
                "Recovery is limited to help, status, mem, reboot, and shutdown",
            );
            display.set_status("emergency recovery console");
            serial::println("RECOVERY_CONSOLE_READY");
            recovery_announced = true;
        }

        if tick.is_multiple_of(25) {
            let now = rtc::read();
            if now.second != last_clock_second {
                last_clock_second = now.second;
                display.set_clock(now.format_clock());
            }
        }

        if !irq_tick_marker_sent && tick >= 100 {
            serial::trace::println("IRQ_TICK_OK");
            irq_tick_marker_sent = true;
        }
        if !display_idle_marker_sent && tick >= 140 {
            serial::println("DISPLAY_IDLE_OK");
            display_idle_marker_sent = true;
        }

        while let Some(next_event) = input_hw::peek_event() {
            let console_busy = runtime.console_process_active() && !runtime.console_input_ready();
            if console_busy
                && !runtime.console_interrupt_armed()
                && matches!(
                    next_event,
                    InputEvent::Key(
                        KeyEvent::Char(_)
                            | KeyEvent::Enter
                            | KeyEvent::Backspace
                            | KeyEvent::ArrowUp
                            | KeyEvent::ArrowDown
                            | KeyEvent::ArrowLeft
                            | KeyEvent::ArrowRight
                            | KeyEvent::Home
                            | KeyEvent::End
                            | KeyEvent::Delete
                            | KeyEvent::Cancel
                    )
                )
            {
                break;
            }
            let Some(event) = input_hw::pop_event() else {
                break;
            };
            handled_event = true;
            runtime.record_input_activity(tick);
            match event {
                InputEvent::Key(KeyEvent::Escape) => {
                    display.dismiss_focused();
                    continue;
                }
                InputEvent::Key(KeyEvent::Tab) => {
                    display.cycle_focus();
                    continue;
                }
                _ => {}
            }
            match runtime.deliver_input(event) {
                Ok(Some(update)) => {
                    apply_process_update(&mut display, update);
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    push_launch_error(&mut display, error);
                    continue;
                }
            }
            match event {
                InputEvent::Key(KeyEvent::Enter) => {
                    if !display.shell_input_active() {
                        continue;
                    }
                    runtime.record_shell_activity(tick);
                    let input = display.take_input();
                    let command = input.as_str();
                    if !command.is_empty() {
                        let mut prompt = FixedText::from_str("recovery> ");
                        prompt.push_str(command);
                        display.push_fixed(LineKind::Prompt, prompt);
                    }
                    execute_recovery(command, &mut display, boot_info);
                }
                InputEvent::Key(KeyEvent::Backspace) => {
                    if !display.shell_input_active() {
                        continue;
                    }
                    runtime.record_shell_activity(tick);
                    let _ = display.input_backspace();
                }
                InputEvent::Key(KeyEvent::Char(byte)) => {
                    if !display.shell_input_active() {
                        continue;
                    }
                    runtime.record_shell_activity(tick);
                    let _ = display.input_push(byte);
                }
                InputEvent::Key(KeyEvent::ArrowUp) => {
                    if !display.shell_input_active() {
                        continue;
                    }
                    runtime.record_shell_activity(tick);
                }
                InputEvent::Key(KeyEvent::ArrowDown) => {
                    if !display.shell_input_active() {
                        continue;
                    }
                    runtime.record_shell_activity(tick);
                }
                InputEvent::Key(
                    KeyEvent::ArrowLeft
                    | KeyEvent::ArrowRight
                    | KeyEvent::Home
                    | KeyEvent::End
                    | KeyEvent::Delete
                    | KeyEvent::Cancel,
                ) => {}
                InputEvent::Key(KeyEvent::Escape) => display.dismiss_focused(),
                InputEvent::Key(KeyEvent::Tab) => display.cycle_focus(),
                InputEvent::MouseMove { buttons, .. } => {
                    display.handle_mouse_move(input_hw::mouse_state().position, buttons.left);
                }
                InputEvent::MouseButton { buttons, .. } => {
                    if buttons.left {
                        runtime.record_desktop_activity(tick);
                        display.handle_mouse_down(input_hw::mouse_state().position);
                    } else {
                        display.end_drag();
                    }
                }
            }
        }

        if tick != last_tick {
            let batch = runtime.advance(tick);
            if batch.vfs_changed {
                display.sync_vfs(runtime.vfs());
            }
            for event in batch.iter() {
                match event {
                    RuntimeEvent::Process(update) => apply_process_update(&mut display, update),
                    RuntimeEvent::Error(error) => push_launch_error(&mut display, error),
                }
            }
            last_tick = tick;
        }

        runtime.finish_iteration(handled_event, tick);
        display.flush(runtime.task_snapshot());
        core::hint::spin_loop();
    }
}

#[allow(dead_code)]
fn execute_recovery(command: &str, display: &mut DisplayManager<'_>, boot_info: &BootInfo) {
    serial::print("recovery: ");
    serial::println(command);

    match recovery::parse(command) {
        RecoveryCommand::Help => {
            display.push_line(
                LineKind::Output,
                "recovery commands: help status mem reboot shutdown",
            );
            display.push_line(
                LineKind::Status,
                "Normal commands require the isolated SHELL.ELF process",
            );
            display.set_status("recovery help printed");
        }
        RecoveryCommand::Status => {
            let mut line = FixedText::from_str("GenOS v0.56 recovery bootabi=");
            line.push_u64(boot_info.version as u64);
            line.push_str(" userabi=");
            line.push_u64(kernel::syscall::USER_ABI_VERSION);
            display.push_fixed(LineKind::Output, line);

            let mut state = FixedText::from_str("ring3-probe=");
            state.push_str(if !cfg!(feature = "validation-boot") {
                "not-run"
            } else if userspace::probe_passed() {
                "passed"
            } else {
                "failed"
            });
            state.push_str(" live-processes=");
            state.push_u64(userspace::active_process_count() as u64);
            display.push_fixed(LineKind::Status, state);

            let irq = interrupts::stats();
            let mut irq_line = FixedText::from_str("irq-ticks=");
            irq_line.push_u64(irq.ticks);
            irq_line.push_str(" keyboard=");
            irq_line.push_u64(irq.keyboard_irqs);
            irq_line.push_str(" mouse=");
            irq_line.push_u64(irq.mouse_irqs);
            display.push_fixed(LineKind::Status, irq_line);
            display.push_fixed(LineKind::Status, rtc::read().format_date_time());
            display.set_status("recovery status sampled");
        }
        RecoveryCommand::Memory => {
            let mut line = FixedText::from_str("usable-bytes=");
            line.push_u64(memory::usable_bytes());
            line.push_str(" allocated-frames=");
            line.push_u64(memory::allocated_frames());
            line.push_str(" recycled-frames=");
            line.push_u64(memory::recycled_frames() as u64);
            display.push_fixed(LineKind::Output, line);
            display.set_status("recovery memory sampled");
        }
        RecoveryCommand::Reboot => arch::reboot(),
        RecoveryCommand::Shutdown => arch::shutdown(),
        RecoveryCommand::Unknown => {
            display.push_line(
                LineKind::Error,
                "Unavailable in Ring 0; normal commands require SHELL.ELF",
            );
            display.set_status("recovery command rejected");
        }
    }
}
#[allow(dead_code)]
fn apply_process_update(display: &mut DisplayManager<'_>, update: userspace::ProcessUpdate) {
    if !update.output.is_empty() {
        let mut line = FixedText::from_str("app[");
        line.push_u64(update.pid as u64);
        line.push_str("]: ");
        line.push_str(update.output.as_str());
        display.push_fixed(LineKind::Output, line);
    }
    if let Some(console) = update.console {
        match console {
            userspace::ConsoleUpdate::Write { kind, text } => display.push_fixed(kind, text),
            userspace::ConsoleUpdate::SetInput(text) => display.set_input(text),
            userspace::ConsoleUpdate::Clear => display.clear_shell(),
        }
    }
    let terminal_state = matches!(
        update.state,
        userspace::ManagedState::Exited
            | userspace::ManagedState::Faulted
            | userspace::ManagedState::Killed
    );
    if update.state != userspace::ManagedState::Ready && (!update.console_process || terminal_state)
    {
        let mut line = FixedText::from_str("ELF task-pid=");
        line.push_u64(update.task_id as u64);
        line.push_str(" state=");
        line.push_str(managed_state_text(update.state));
        line.push_str(" exit=");
        line.push_u64(update.exit_code as u64);
        line.push_str(" preempt=");
        line.push_u64(update.preemptions);
        display.push_fixed(LineKind::Status, line);
        display.refresh_task_manager();
    }
}

#[allow(dead_code)]
fn managed_state_text(state: userspace::ManagedState) -> &'static str {
    match state {
        userspace::ManagedState::Ready => "ready",
        userspace::ManagedState::Sleeping => "sleeping",
        userspace::ManagedState::Waiting => "waiting",
        userspace::ManagedState::Exited => "exited",
        userspace::ManagedState::Faulted => "fault",
        userspace::ManagedState::Killed => "killed",
    }
}

#[allow(dead_code)]
fn push_launch_error(display: &mut DisplayManager<'_>, error: userspace::LaunchError) {
    let text = match error {
        userspace::LaunchError::ImageUnavailable => "userspace process not found",
        userspace::LaunchError::ProcessBuildFailed => "INIT.ELF failed validation or mapping",
        userspace::LaunchError::ProcessFaulted => "INIT.ELF terminated with a CPU fault",
        userspace::LaunchError::InvalidResult => "process is not in the required state",
        userspace::LaunchError::ProcessTableFull => "userspace process table is full; wait first",
    };
    display.push_line(LineKind::Error, text);
    display.set_status("userspace lifecycle error");
}
