#![no_std]
#![no_main]

use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};

use genos_shell::{
    editor::Editor,
    parser::{self, Command},
    script::{self, ErrorKind, Host},
};
// Keep immutable message bytes in spare private RW/NX data-page space. This
// balances the existing one-data/eight-text-page limits; the process header's
// dedicated section remains first. Rust never exposes mutable message references.
macro_rules! static_text {
    ($text:literal) => {{
        #[link_section = ".data.messages"]
        static TEXT: [u8; $text.len()] = *$text;
        &TEXT
    }};
}

#[cfg(not(feature = "validation-boot"))]
mod perf;
mod pipeline_native;
mod traps;

// Keep the runtime API spelling while sharing selected shell-local trap bodies.
mod runtime {
    pub use super::traps::{
        close_handle, console_interrupt, console_write, create_directory, network_config,
        open_file, open_file_with_rights, process_kill, process_launch, process_reap,
        process_status, read_directory, read_handle, sleep, stat_handle, write_handle,
    };
    #[cfg(feature = "validation-boot")]
    pub use super::traps::{
        socket_accept, socket_bind, socket_close, socket_connect, socket_listen, socket_open,
        socket_receive, socket_send, socket_shutdown, socket_status, socket_wait,
    };
    pub use genos_user_runtime::*;
}

#[cfg(feature = "validation-boot")]
mod file_quota_probe;

#[cfg(feature = "validation-boot")]
const HTTP_REQUEST: &[u8] =
    static_text!(b"GET / HTTP/1.1\r\nHost: genos.test\r\nConnection: close\r\n\r\n");
#[cfg(feature = "validation-boot")]
const HTTP_SUCCESS: &[u8] = static_text!(b"HTTP/1.1 200");
#[cfg(feature = "validation-boot")]
const HTTP_BODY: &[u8] = static_text!(b"GENOS_OK");
#[cfg(feature = "validation-boot")]
const STORAGE_STATUS_PATH: &[u8] = static_text!(b"/STORAGE.STATUS");
#[cfg(feature = "validation-boot")]
const HISTORY_PROBE: &[u8] = static_text!(b"echo history");

const LINE_CAPACITY: usize = runtime::CONSOLE_TEXT_MAX;
#[cfg(feature = "validation-boot")]
const READY: &[u8] = b"SHELL.ELF ready - filesystem, network, and process control run in Ring 3";
#[cfg(not(feature = "validation-boot"))]
const READY: &[u8] = static_text!(b"GenOS shell - type help to list commands.");
const HELP: &[&[u8]] = &[
    static_text!(b"Commands: help clear uname net mem"),
    #[cfg(not(feature = "validation-boot"))]
    static_text!(b"Perf: perf perfping perfstream perfnet perfudp perftcp"),
    static_text!(b"Network: ping IPV4 | dns [--aaaa] NAME [SERVER_IPV4 PORT]"),
    static_text!(b"Text: echo TEXT (quotes/backslash escapes)"),
    static_text!(b"Scripts: source PATH; optional startup /USER/STARTUP.SH"),
    static_text!(b"Session: exit [0..255] | shutdown | reboot"),
    static_text!(b"Files: ls [PATH] | cat PATH | stat PATH | touch PATH"),
    static_text!(b"Write: write PATH TEXT | append PATH TEXT"),
    static_text!(b"Tools: cp SOURCE TARGET | mv SOURCE TARGET (replace files)"),
    static_text!(b"Lines: edit PATH LINE TEXT | addline PATH TEXT | delline PATH LINE"),
    static_text!(b"Paths: pwd | cd [PATH] | mkdir PATH | rm PATH"),
    static_text!(b"Programs: NAME PATH or run NAME PATH; run init [hold]"),
    static_text!(b"Jobs: ps | kill/wait JOB | quota [0..8]"),
    #[cfg(feature = "validation-boot")]
    static_text!(b"Pipes: see docs"),
    #[cfg(not(feature = "validation-boot"))]
    b"Pipes: cat < FILE | upper | match TEXT > OUT; filters: upper lower match",
    #[cfg(not(feature = "validation-boot"))]
    b"Background: bg PIPELINE > FILE | jobs | fg ID | cancel ID",
    #[cfg(not(feature = "validation-boot"))]
    b"Pipelines: pause/resume/stop %ID | waitfor %ID TICKS",
    #[cfg(not(feature = "validation-boot"))]
    b"Session: status | space | uptime | history | history clear",
    #[cfg(not(feature = "validation-boot"))]
    b"Process: inspect JOB | pause/resume/stop JOB or all | reap",
    #[cfg(not(feature = "validation-boot"))]
    b"Wait: waitfor JOB TICKS (0..1000). Timeout keeps the job.",
    #[cfg(not(feature = "validation-boot"))]
    b"Storage: /USER persistent, /TMP session. Each 1 MiB/file, 2 MiB pool. See space.",
    static_text!(b"Use /USER/... for files; JOB is the number shown by run or ps."),
];
// Console writes have a fixed ABI budget. A growing one-line help string used
// to exceed that budget and silently produce no help at all.
const _: () = {
    let mut index = 0;
    while index < HELP.len() {
        assert!(HELP[index].len() <= runtime::CONSOLE_TEXT_MAX);
        index += 1;
    }
};
const UNAME: &[u8] = static_text!(b"GenOS v0.56 ring3-shell x86_64 ABI 19");
const UNKNOWN: &[u8] = static_text!(b"unknown userspace command");
const DIRECTORY_ERROR: &[u8] = static_text!(b"directory unavailable");
const FILE_ERROR: &[u8] = static_text!(b"file unavailable");
const MUTATION_ERROR: &[u8] = static_text!(b"file change denied; use /USER/FILE");
#[cfg(feature = "validation-boot")]
const MUTATION_PROOF_PATH: &[u8] = static_text!(b"/USER/SHELL.TXT");
#[cfg(feature = "validation-boot")]
const MUTATION_PROOF_FIRST: &[u8] = static_text!(b"Ring 3 shell file mutation");
#[cfg(feature = "validation-boot")]
const MUTATION_PROOF_APPEND: &[u8] = static_text!(b" is ready.");
#[cfg(feature = "validation-boot")]
const MUTATION_PROOF_EXPECTED: &[u8] = static_text!(b"Ring 3 shell file mutation is ready.");
const JOB_CAPACITY: usize = runtime::PROCESS_HANDLE_CAPACITY as usize;
const HISTORY_CAPACITY: usize = 8;
// One full session file plus the EOF probe. The kernel fills each ordinary
// read up to its 128-byte limit unless the file ends first.
const MAX_FILE_READS: usize = (1 << 20) / runtime::FILE_READ_MAX;
const COMMAND_WORDS: &[u8] = parser::COMMAND_WORDS;
#[cfg(feature = "validation-boot")]
const NAMESPACE_PROOF_DIRECTORY: &[u8] = b"ABI14";

#[cfg(feature = "validation-boot")]
use genos_shell::storage_status::{self, StorageMode};

#[derive(Clone, Copy)]
#[repr(C)]
struct Job {
    id: u64,
    handle: u64,
}

impl Job {
    const fn empty() -> Self {
        Self { id: 0, handle: 0 }
    }
}

#[repr(C)]
struct ShellData {
    header: runtime::UserProcessHeader,
    event: runtime::UserInputEvent,
    system_info: runtime::UserSystemInfo,
    network_config: runtime::UserNetworkConfig,
    file_stat: runtime::UserFileStat,
    directory_entry: runtime::UserDirectoryEntry,
    process_status: runtime::UserProcessStatus,
    socket_status: runtime::UserSocketStatus,
    jobs: [Job; JOB_CAPACITY],
    next_job_id: u64,
    file_buffer: [u8; runtime::FILE_READ_MAX],
    editor: Editor<LINE_CAPACITY, HISTORY_CAPACITY>,
}

#[used]
#[link_section = ".data.process"]
static mut DATA: ShellData = ShellData {
    header: runtime::UserProcessHeader::empty(),
    event: runtime::UserInputEvent::empty(),
    system_info: runtime::UserSystemInfo::empty(),
    network_config: runtime::UserNetworkConfig::empty(),
    file_stat: runtime::UserFileStat::empty(),
    directory_entry: runtime::UserDirectoryEntry::empty(),
    process_status: runtime::UserProcessStatus::empty(),
    socket_status: runtime::UserSocketStatus::empty(),
    jobs: [Job::empty(); JOB_CAPACITY],
    next_job_id: 1,
    file_buffer: [0; runtime::FILE_READ_MAX],
    editor: Editor::new(),
};

#[no_mangle]
pub extern "C" fn _start(console: u64, supervisor: u64) -> ! {
    unsafe {
        write_volatile(addr_of_mut!(DATA.header.token), console);
    }
    if runtime::ping() != runtime::PING_REPLY || runtime::abi_version() != runtime::ABI_VERSION {
        runtime::exit(255);
    }
    let info = unsafe { &mut *addr_of_mut!(DATA.system_info) };
    if runtime::system_info(info) != core::mem::size_of::<runtime::UserSystemInfo>() as u64
        || info.image_layout_version != runtime::IMAGE_LAYOUT_VERSION
        || info.executable_page_capacity != runtime::EXECUTABLE_PAGE_CAPACITY
    {
        runtime::exit(246);
    }
    #[cfg(feature = "validation-boot")]
    run_startup_validation(console, supervisor);
    run_script(
        console,
        script::STARTUP_PATH,
        true,
        #[cfg(not(feature = "validation-boot"))]
        None,
    );
    if runtime::console_write(console, READY, runtime::CONSOLE_LINE_STATUS) != READY.len() as u64 {
        runtime::exit(254);
    }

    #[cfg(not(feature = "validation-boot"))]
    let mut backends = core::array::from_fn(|_| pipeline_native::Native {
        console,
        supervisor,
    });
    #[cfg(not(feature = "validation-boot"))]
    let mut background = genos_shell::pipeline_run::Table::new(&mut backends);
    loop {
        let event = unsafe { &mut *addr_of_mut!(DATA.event) };
        #[cfg(not(feature = "validation-boot"))]
        let received = if background.advance() {
            let size = runtime::wait_input_tick(event, runtime::INPUT_MASK_KEYBOARD);
            if size == 0 {
                continue;
            }
            size
        } else {
            runtime::wait_input(event, runtime::INPUT_MASK_KEYBOARD)
        };
        #[cfg(feature = "validation-boot")]
        let received = runtime::wait_input(event, runtime::INPUT_MASK_KEYBOARD);
        if received != core::mem::size_of::<runtime::UserInputEvent>() as u64 {
            runtime::exit(253);
        }
        if event.kind != runtime::INPUT_KIND_KEY {
            continue;
        }
        if event.code == runtime::KEY_ENTER {
            execute(
                console,
                supervisor,
                #[cfg(not(feature = "validation-boot"))]
                &mut background,
            );
        } else {
            let editor = unsafe { &mut *addr_of_mut!(DATA.editor) };
            match event.code {
                runtime::KEY_CHAR if (0x20..=0x7e).contains(&event.value0) => {
                    editor.insert(event.value0 as u8);
                }
                runtime::KEY_BACKSPACE => {
                    editor.backspace();
                }
                runtime::KEY_DELETE => {
                    editor.delete();
                }
                runtime::KEY_ARROW_LEFT => editor.left(),
                runtime::KEY_ARROW_RIGHT => editor.right(),
                runtime::KEY_HOME => editor.home(),
                runtime::KEY_END => editor.end(),
                runtime::KEY_ARROW_UP => {
                    editor.history_up();
                }
                runtime::KEY_ARROW_DOWN => {
                    editor.history_down();
                }
                runtime::KEY_TAB => {
                    editor.complete_command(COMMAND_WORDS);
                }
                runtime::KEY_CANCEL => editor.clear_line(),
                _ => continue,
            }
        }
        let line = unsafe { (&*addr_of!(DATA.editor)).line() };
        if runtime::console_set_input(console, line) != line.len() as u64 {
            runtime::exit(252);
        }
    }
}

#[cfg(feature = "validation-boot")]
#[cold]
fn run_startup_validation(console: u64, supervisor: u64) {
    // SAFETY: the kernel updates the aligned preemption counter in this process
    // header on timer return; volatile reads observe it without creating a
    // mutable alias. Only the validation image deliberately waits for a tick.
    while unsafe { read_volatile(addr_of!(DATA.header.preemptions)) } == 0 {
        core::hint::spin_loop();
    }
    let root = runtime::open_file(b"/");
    if handle_error(root) {
        runtime::exit(249);
    }
    let entry = unsafe { &mut *addr_of_mut!(DATA.directory_entry) };
    if runtime::read_directory(root, 0, entry)
        != core::mem::size_of::<runtime::UserDirectoryEntry>() as u64
        || runtime::close_handle(root) != 0
    {
        runtime::exit(249);
    }
    let Some(storage_mode) = prove_storage_status(console) else {
        runtime::exit(243);
    };
    match storage_mode {
        StorageMode::ReadOnly => {
            if !prove_read_only_storage(console) {
                runtime::exit(248);
            }
        }
        StorageMode::Unavailable => {
            if !prove_unavailable_storage(console) {
                runtime::exit(248);
            }
        }
        StorageMode::Quarantined => {
            if !prove_storage_denial(console, false) {
                runtime::exit(248);
            }
        }
        StorageMode::Writable => {
            if !prove_file_mutation(console) {
                runtime::exit(248);
            }
            // SAFETY: single-threaded startup owns these disjoint output
            // fields. Timer returns update only the separate process header;
            // neither reference escapes the synchronous quota probe.
            let (buffer, stat) = unsafe {
                (
                    &mut *addr_of_mut!(DATA.file_buffer),
                    &mut *addr_of_mut!(DATA.file_stat),
                )
            };
            if !file_quota_probe::run(console, buffer, stat) {
                runtime::exit(240);
            }
            if !prove_namespace_mutation() {
                runtime::exit(245);
            }
        }
    }
    if !prove_history() {
        runtime::exit(244);
    }
    if !prove_socket_capabilities(console, supervisor) {
        runtime::exit(241);
    }
    if !prove_network(console) {
        runtime::exit(242);
    }
    if !prove_process_control(supervisor) {
        runtime::exit(247);
    }
}

#[cfg(feature = "validation-boot")]
#[cold]
fn prove_socket_capabilities(console: u64, supervisor: u64) -> bool {
    let config = unsafe { &mut *addr_of_mut!(DATA.network_config) };
    let network_available = match runtime::network_config(config) {
        runtime::ERROR_UNAVAILABLE => false,
        length if length == core::mem::size_of::<runtime::UserNetworkConfig>() as u64 => true,
        _ => return false,
    };
    let udp = runtime::socket_open(runtime::SOCKET_PROTOCOL_UDP);
    let udp_target = if network_available { config.dns } else { 1 };
    if handle_error(udp) || runtime::socket_connect(udp, udp_target, 53) != 0 {
        return false;
    }
    let status = unsafe { &mut *addr_of_mut!(DATA.socket_status) };
    if runtime::socket_status(udp, status)
        != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || status.protocol != runtime::SOCKET_PROTOCOL_UDP
        || status.state != runtime::SOCKET_STATE_ESTABLISHED
        || status.readiness & runtime::SOCKET_READY_CONNECTED == 0
        || runtime::socket_status(udp ^ (1 << 8), status) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }

    if network_available {
        let mut query = [0; genos_shell::dns::QUERY_LEN];
        if genos_shell::dns::query(genos_shell::dns::RecordType::A, &mut query).is_none() {
            return false;
        }
        if runtime::socket_send(udp, &query) != query.len() as u64 {
            return false;
        }
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let mut received = None;
        for _ in 0..200 {
            let result = runtime::socket_receive(udp, buffer);
            if result == runtime::ERROR_WOULD_BLOCK {
                if runtime::sleep(1) != 0 {
                    return false;
                }
                continue;
            }
            if handle_error(result) || result as usize > buffer.len() {
                return false;
            }
            received = Some(result as usize);
            break;
        }
        let Some(length) = received else {
            return false;
        };
        if genos_shell::dns::first_address(&buffer[..length], genos_shell::dns::RecordType::A)
            .is_none()
        {
            return false;
        }
        let message = static_text!(b"asynchronous UDP socket ready");
        if runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            != message.len() as u64
        {
            return false;
        }
    }
    if runtime::socket_close(udp) != 0
        || runtime::socket_status(udp, status) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }

    if network_available && !prove_socket_timeout_and_cancellation(config, status) {
        return false;
    }

    if !prove_async_tcp(console, network_available.then_some(&*config), status) {
        return false;
    }
    if !prove_listener_authority(console, status) {
        return false;
    }
    if network_available && !prove_passive_tcp_accept(console, supervisor, status) {
        return false;
    }
    let message = static_text!(b"nonblocking socket capabilities ready");
    runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS) == message.len() as u64
}

#[cfg(feature = "validation-boot")]
#[inline(never)]
#[cold]
fn prove_listener_authority(console: u64, status: &mut runtime::UserSocketStatus) -> bool {
    const PORT: u16 = 18081;
    let listener = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(listener)
        || runtime::socket_bind(listener, runtime::SOCKET_LISTENER_PORT_MIN as u16 - 1)
            != runtime::ERROR_INVALID_ARGUMENT
        || runtime::socket_bind(listener ^ (1 << 8), PORT) != runtime::ERROR_INVALID_ARGUMENT
        || runtime::socket_bind(listener, PORT) != 0
        || runtime::socket_status(listener, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || status.state != runtime::SOCKET_STATE_BOUND
        || status.readiness & runtime::SOCKET_READY_WRITABLE != 0
        || runtime::socket_listen(listener, runtime::SOCKET_LISTENER_BACKLOG_CAPACITY + 1)
            != runtime::ERROR_INVALID_ARGUMENT
        || runtime::socket_listen(listener, runtime::SOCKET_LISTENER_BACKLOG_CAPACITY) != 0
        || runtime::socket_status(listener, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || status.state != runtime::SOCKET_STATE_LISTENING
        || status.readiness & (runtime::SOCKET_READY_READABLE | runtime::SOCKET_READY_ACCEPT) != 0
        || runtime::socket_accept(listener) != runtime::ERROR_WOULD_BLOCK
        || runtime::socket_listen(listener ^ (1 << 8), 1) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }

    let duplicate = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(duplicate)
        || runtime::socket_bind(duplicate, PORT) != runtime::ERROR_UNAVAILABLE
        || runtime::socket_close(duplicate) != 0
        || runtime::socket_close(listener) != 0
        || runtime::socket_accept(listener) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }

    let rebound = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(rebound)
        || runtime::socket_bind(rebound, PORT) != 0
        || runtime::socket_listen(rebound, 1) != 0
        || runtime::socket_close(rebound) != 0
    {
        return false;
    }
    let message = static_text!(b"listener capability authority ready");
    runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS) == message.len() as u64
}

#[cfg(feature = "validation-boot")]
#[inline(never)]
fn prove_passive_tcp_accept(
    console: u64,
    supervisor: u64,
    status: &mut runtime::UserSocketStatus,
) -> bool {
    const PORT: u16 = 18081;
    const REQUEST_PREFIX: &[u8] = static_text!(b"GENOS_PING");
    const MAX_CLIENTS: usize = 2;
    const PHASE_RECEIVE: u8 = 0;
    const PHASE_DRAIN: u8 = 1;
    const PHASE_CLOSING: u8 = 2;
    let listener = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(listener)
        || runtime::socket_bind(listener, PORT) != 0
        || runtime::socket_listen(listener, runtime::SOCKET_LISTENER_BACKLOG_CAPACITY) != 0
        || runtime::socket_wait(
            listener,
            runtime::SOCKET_READY_ACCEPT | runtime::SOCKET_READY_ERROR,
            1,
        ) != runtime::ERROR_TIMED_OUT
    {
        return false;
    }
    let listening = static_text!(b"passive TCP listener ready");
    if runtime::console_write(console, listening, runtime::CONSOLE_LINE_STATUS)
        != listening.len() as u64
    {
        return false;
    }

    // A bounded multi-client service window: new peers are accepted while
    // already accepted clients progress through receive, response, drain, and
    // close, and a client that fails or resets is closed so its slot serves a
    // replacement. Waiting for one client never starves another stream.
    let mut clients: [Option<(u64, u8, u8)>; MAX_CLIENTS] = [None; MAX_CLIENTS];
    let mut accepted_any = false;
    let mut completed = 0u32;
    let mut wait_cursor = 0usize;
    for iteration in 0..400 {
        if !accepted_any && iteration >= 80 {
            break;
        }
        if let Some(free) = clients.iter().position(Option::is_none) {
            let handle = runtime::socket_accept(listener);
            if handle != runtime::ERROR_WOULD_BLOCK && handle != runtime::ERROR_UNAVAILABLE {
                if handle_error(handle)
                    || runtime::socket_status(handle, status)
                        != core::mem::size_of::<runtime::UserSocketStatus>() as u64
                    || status.protocol != runtime::SOCKET_PROTOCOL_TCP_STREAM
                    || !matches!(
                        status.state,
                        runtime::SOCKET_STATE_ESTABLISHED | runtime::SOCKET_STATE_READ_CLOSED
                    )
                {
                    return false;
                }
                if runtime::socket_wait(
                    handle,
                    runtime::SOCKET_READY_WRITABLE | runtime::SOCKET_READY_ERROR,
                    1,
                ) & runtime::SOCKET_READY_WRITABLE
                    == 0
                {
                    return false;
                }
                clients[free] = Some((handle, PHASE_RECEIVE, 0));
                if !accepted_any {
                    accepted_any = true;
                    launch_job(
                        console,
                        supervisor,
                        runtime::PROCESS_MODE_NORMAL,
                        Some((b"owner", b"owner")),
                    );
                    let message = static_text!(b"passive TCP accept ready");
                    if runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
                        != message.len() as u64
                    {
                        return false;
                    }
                }
            }
        }
        for entry in &mut clients {
            let Some((handle, phase, exchanges)) = *entry else {
                continue;
            };
            if runtime::socket_status(handle, status)
                != core::mem::size_of::<runtime::UserSocketStatus>() as u64
            {
                return false;
            }
            if status.state == runtime::SOCKET_STATE_FAILED {
                // A reset or timed-out peer releases its slot so a retrying
                // client can be accepted without ending the service window.
                if runtime::socket_close(handle) != 0 {
                    return false;
                }
                *entry = None;
                continue;
            }
            match phase {
                PHASE_RECEIVE => {
                    let file_buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
                    let input = &mut file_buffer[..runtime::SOCKET_BUFFER_CAPACITY as usize];
                    let result = runtime::socket_receive(handle, input);
                    if result == runtime::ERROR_WOULD_BLOCK {
                        if status.state == runtime::SOCKET_STATE_READ_CLOSED {
                            if runtime::socket_shutdown(handle, runtime::SOCKET_SHUTDOWN_WRITE) != 0
                            {
                                return false;
                            }
                            *entry = Some((handle, PHASE_CLOSING, exchanges));
                        }
                        continue;
                    }
                    let length = result as usize;
                    if handle_error(result)
                        || length > input.len()
                        || length < REQUEST_PREFIX.len()
                        || &input[..REQUEST_PREFIX.len()] != REQUEST_PREFIX
                    {
                        return false;
                    }
                    // Answer in place: GENOS_PING<suffix> becomes
                    // GENOS_PONG<suffix>, so each client can verify its own
                    // stream's exact response.
                    // The validated prefixes differ only at byte seven.
                    input[7] ^= b'I' ^ b'O';
                    if runtime::socket_send(handle, &input[..length]) != length as u64 {
                        return false;
                    }
                    *entry = Some((handle, PHASE_DRAIN, exchanges.saturating_add(1)));
                }
                PHASE_DRAIN => {
                    if status.queued_send != 0 {
                        continue;
                    }
                    if status.state == runtime::SOCKET_STATE_READ_CLOSED {
                        if runtime::socket_shutdown(handle, runtime::SOCKET_SHUTDOWN_WRITE) != 0 {
                            return false;
                        }
                        *entry = Some((handle, PHASE_CLOSING, exchanges));
                    } else {
                        *entry = Some((handle, PHASE_RECEIVE, exchanges));
                    }
                }
                PHASE_CLOSING => {
                    if status.state == runtime::SOCKET_STATE_CLOSED
                        && status.readiness & runtime::SOCKET_READY_CLOSED != 0
                    {
                        if runtime::socket_close(handle) != 0 {
                            return false;
                        }
                        *entry = None;
                        completed += 1;
                    }
                }
                _ => return false,
            }
        }
        if completed as usize >= MAX_CLIENTS {
            break;
        }
        let mut wait_target = listener;
        let mut wait_mask = runtime::SOCKET_READY_ACCEPT | runtime::SOCKET_READY_ERROR;
        for offset in 0..MAX_CLIENTS {
            let index = (wait_cursor + offset) % MAX_CLIENTS;
            if let Some((handle, phase, _)) = clients[index] {
                wait_target = handle;
                wait_mask = match phase {
                    PHASE_RECEIVE => {
                        runtime::SOCKET_READY_READABLE
                            | runtime::SOCKET_READY_CLOSED
                            | runtime::SOCKET_READY_ERROR
                    }
                    PHASE_DRAIN => {
                        // Writable reports spare queue capacity, not that the
                        // previous send was acknowledged. A small in-flight
                        // response can remain writable throughout RTO backoff.
                        // Yield for the bounded timeout before polling its
                        // queued bytes again instead of spending the service
                        // iteration budget on immediately-ready waits.
                        runtime::SOCKET_READY_CLOSED | runtime::SOCKET_READY_ERROR
                    }
                    PHASE_CLOSING => runtime::SOCKET_READY_CLOSED | runtime::SOCKET_READY_ERROR,
                    _ => return false,
                };
                wait_cursor = (index + 1) % MAX_CLIENTS;
                break;
            }
        }
        let waited = runtime::socket_wait(wait_target, wait_mask, 2);
        if handle_error(waited) && waited != runtime::ERROR_TIMED_OUT {
            return false;
        }
    }
    for entry in &mut clients {
        if let Some((handle, _, _)) = entry.take() {
            if runtime::socket_close(handle) != 0 {
                return false;
            }
        }
    }
    if runtime::socket_close(listener) != 0 {
        return false;
    }
    if !accepted_any {
        return true;
    }
    control_job(console, b"1", Action::Wait);
    if completed == 0 {
        return false;
    }
    let message = static_text!(b"passive TCP stream ready");
    if runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
        != message.len() as u64
    {
        return false;
    }
    let readiness = static_text!(b"socket readiness wait ready");
    if runtime::console_write(console, readiness, runtime::CONSOLE_LINE_STATUS)
        != readiness.len() as u64
    {
        return false;
    }
    if completed as usize >= MAX_CLIENTS {
        let message = static_text!(b"concurrent passive TCP streams ready");
        return runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            == message.len() as u64;
    }
    true
}

#[cfg(feature = "validation-boot")]
fn prove_async_tcp(
    console: u64,
    config: Option<&runtime::UserNetworkConfig>,
    status: &mut runtime::UserSocketStatus,
) -> bool {
    let tcp = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    let target = config.map_or(0x0a00_0202, |config| config.gateway);
    if handle_error(tcp)
        || runtime::socket_connect(tcp, target, 18080) != 0
        || runtime::socket_status(tcp, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || !matches!(
            status.state,
            runtime::SOCKET_STATE_CONNECTING | runtime::SOCKET_STATE_ESTABLISHED
        )
    {
        return false;
    }
    let Some(config) = config else {
        return runtime::socket_close(tcp) == 0;
    };

    let request = HTTP_REQUEST;
    if runtime::socket_send(tcp, request) != request.len() as u64 {
        return false;
    }
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let mut completed = false;
    for _ in 0..160 {
        let result = runtime::socket_receive(tcp, buffer);
        if result != runtime::ERROR_WOULD_BLOCK {
            if handle_error(result)
                || result as usize > buffer.len()
                || !buffer[..result as usize].starts_with(HTTP_SUCCESS)
                || !contains_bytes(&buffer[..result as usize], HTTP_BODY)
            {
                return false;
            }
            completed = true;
            break;
        }
        if runtime::socket_status(tcp, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        {
            return false;
        }
        if status.state == runtime::SOCKET_STATE_FAILED {
            break;
        }
        if runtime::sleep(1) != 0 {
            return false;
        }
    }
    if runtime::socket_close(tcp) != 0 {
        return false;
    }
    if completed {
        let message = static_text!(b"asynchronous TCP socket ready");
        if runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            != message.len() as u64
        {
            return false;
        }
    }

    let refused = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(refused)
        || runtime::socket_connect(refused, config.gateway, 1) != 0
        || runtime::socket_send(refused, b"refused") != 7
    {
        return false;
    }
    let mut failed = false;
    for _ in 0..100 {
        if runtime::socket_status(refused, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        {
            return false;
        }
        if status.state == runtime::SOCKET_STATE_FAILED {
            failed = status.readiness & runtime::SOCKET_READY_ERROR != 0;
            break;
        }
        if runtime::sleep(1) != 0 {
            return false;
        }
    }
    if !failed || runtime::socket_close(refused) != 0 {
        return false;
    }

    let mut canceled_target = config.address.to_be_bytes();
    canceled_target[3] = 253;
    let canceled = runtime::socket_open(runtime::SOCKET_PROTOCOL_TCP_STREAM);
    if handle_error(canceled)
        || runtime::socket_connect(canceled, u32::from_be_bytes(canceled_target), 9) != 0
        || runtime::socket_send(canceled, b"cancel") != 6
        || runtime::socket_shutdown(canceled, runtime::SOCKET_SHUTDOWN_WRITE) != 0
        || runtime::sleep(1) != 0
        || runtime::socket_status(canceled, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || status.state != runtime::SOCKET_STATE_WRITE_CLOSED
        || status.queued_send != 0
        || runtime::socket_close(canceled) != 0
    {
        return false;
    }
    true
}

#[cfg(feature = "validation-boot")]
#[inline(never)]
fn prove_socket_timeout_and_cancellation(
    config: &runtime::UserNetworkConfig,
    status: &mut runtime::UserSocketStatus,
) -> bool {
    let timeout = runtime::socket_open(runtime::SOCKET_PROTOCOL_UDP);
    if handle_error(timeout)
        || runtime::socket_connect(timeout, config.gateway, 1) != 0
        || runtime::socket_send(timeout, b"timeout") != 7
    {
        return false;
    }
    let mut timed_out = false;
    for _ in 0..160 {
        if runtime::socket_status(timeout, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        {
            return false;
        }
        if status.state == runtime::SOCKET_STATE_FAILED {
            timed_out = status.readiness & runtime::SOCKET_READY_ERROR != 0;
            break;
        }
        if runtime::sleep(1) != 0 {
            return false;
        }
    }
    if !timed_out || runtime::socket_close(timeout) != 0 {
        return false;
    }

    let mut canceled_target = config.address.to_be_bytes();
    canceled_target[3] = 254;
    let canceled = runtime::socket_open(runtime::SOCKET_PROTOCOL_UDP);
    if handle_error(canceled)
        || runtime::socket_connect(canceled, u32::from_be_bytes(canceled_target), 9) != 0
        || runtime::socket_send(canceled, b"cancel") != 6
        || runtime::socket_shutdown(canceled, runtime::SOCKET_SHUTDOWN_WRITE) != 0
        || runtime::sleep(1) != 0
        || runtime::socket_status(canceled, status)
            != core::mem::size_of::<runtime::UserSocketStatus>() as u64
        || status.state != runtime::SOCKET_STATE_WRITE_CLOSED
        || status.queued_send != 0
        || runtime::socket_close(canceled) != 0
    {
        return false;
    }
    true
}

#[cfg(feature = "validation-boot")]
fn prove_storage_status(console: u64) -> Option<StorageMode> {
    if runtime::open_file_with_rights(
        STORAGE_STATUS_PATH,
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
    ) != runtime::ERROR_INVALID_ARGUMENT
    {
        return None;
    }
    let handle = runtime::open_file(STORAGE_STATUS_PATH);
    if handle_error(handle) {
        return None;
    }
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let read = runtime::read_handle(handle, buffer) as usize;
    if read > buffer.len() || runtime::close_handle(handle) != 0 {
        return None;
    }
    let status = &buffer[..read];
    let storage_mode = storage_status::parse(status)?;
    let message: &[u8] = match storage_mode {
        StorageMode::Writable => static_text!(b"storage status visible"),
        StorageMode::ReadOnly => static_text!(b"storage read-only visible"),
        StorageMode::Unavailable => static_text!(b"storage failure visible"),
        StorageMode::Quarantined => static_text!(b"storage write quarantine visible"),
    };
    if runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
        != message.len() as u64
    {
        return None;
    }

    if !prove_session_file_readable() {
        return None;
    }
    let message = static_text!(b"RAMFS temp visible");
    (runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS) == message.len() as u64)
        .then_some(storage_mode)
}

#[cfg(feature = "validation-boot")]
// Both storage admission and the post-denial proof use this syscall/read
// sequence. Keep one copy inside the fixed eight-page executable budget.
#[inline(never)]
fn prove_session_file_readable() -> bool {
    let temp = runtime::open_file(static_text!(b"/TMP/SESSION.TXT"));
    if handle_error(temp) {
        return false;
    }
    // SAFETY: this single-threaded startup probe exclusively borrows its
    // process-local scratch buffer until the synchronous read completes.
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let read = runtime::read_handle(temp, buffer) as usize;
    let preserved =
        read <= buffer.len() && &buffer[..read] == static_text!(b"session-only RAM data");
    let closed = runtime::close_handle(temp) == 0;
    preserved && closed
}

#[cfg(feature = "validation-boot")]
fn prove_network(console: u64) -> bool {
    let config = unsafe { &mut *addr_of_mut!(DATA.network_config) };
    let configured = runtime::network_config(config);
    if configured == runtime::ERROR_UNAVAILABLE {
        return true;
    }
    if configured != core::mem::size_of::<runtime::UserNetworkConfig>() as u64
        || config.address == 0
        || config.gateway == 0
        || config.dns == 0
    {
        return false;
    }

    let mut query = [0; genos_shell::dns::QUERY_LEN];
    if genos_shell::dns::query(genos_shell::dns::RecordType::A, &mut query).is_none() {
        return false;
    }
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let dns_len = runtime::udp_exchange(config.dns, 53, &query, buffer);
    if handle_error(dns_len) || dns_len as usize > buffer.len() {
        return true;
    }
    let Some(_resolved) = genos_shell::dns::first_address(
        &buffer[..dns_len as usize],
        genos_shell::dns::RecordType::A,
    ) else {
        return true;
    };
    let dns_message = static_text!(b"network DNS resolved");
    if runtime::console_write(console, dns_message, runtime::CONSOLE_LINE_STATUS)
        != dns_message.len() as u64
    {
        return false;
    }

    let request = HTTP_REQUEST;
    let http_len = runtime::tcp_exchange(config.gateway, 18080, request, buffer);
    if handle_error(http_len)
        || http_len as usize > buffer.len()
        || !buffer[..http_len as usize].starts_with(HTTP_SUCCESS)
        || !contains_bytes(&buffer[..http_len as usize], HTTP_BODY)
    {
        return true;
    }
    let http_message = static_text!(b"network HTTP complete");
    if runtime::console_write(console, http_message, runtime::CONSOLE_LINE_STATUS)
        != http_message.len() as u64
    {
        return false;
    }

    if runtime::tcp_exchange(config.gateway, 1, request, buffer) != runtime::ERROR_UNAVAILABLE {
        return false;
    }
    let timeout_message = static_text!(b"network timeout handled");
    if runtime::console_write(console, timeout_message, runtime::CONSOLE_LINE_STATUS)
        != timeout_message.len() as u64
    {
        return false;
    }
    let diagnostics = static_text!(b"network diagnostics ready");
    runtime::console_write(console, diagnostics, runtime::CONSOLE_LINE_STATUS)
        == diagnostics.len() as u64
}

#[cfg(feature = "validation-boot")]
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

#[cfg(feature = "validation-boot")]
fn prove_history() -> bool {
    let mut editor: Editor<LINE_CAPACITY, HISTORY_CAPACITY> = Editor::new();
    let _ = editor.load(b"uname");
    editor.remember();
    editor.clear_line();
    let _ = editor.load(HISTORY_PROBE);
    editor.remember();
    editor.clear_line();
    editor.history_up();
    let newest = matches(editor.line(), HISTORY_PROBE);
    editor.history_up();
    let oldest = matches(editor.line(), b"uname");
    editor.history_down();
    let forward = matches(editor.line(), HISTORY_PROBE);
    editor.history_down();
    let cleared = editor.line().is_empty();
    newest && oldest && forward && cleared
}

#[inline(never)]
fn execute(
    console: u64,
    supervisor: u64,
    #[cfg(not(feature = "validation-boot"))] background: &mut genos_shell::pipeline_run::Table<
        '_,
        pipeline_native::Native,
    >,
) {
    let editor = unsafe { &mut *addr_of_mut!(DATA.editor) };
    let len = editor.line().len();
    let mut command = [0u8; LINE_CAPACITY];
    for (target, source) in command.iter_mut().zip(editor.line()) {
        *target = *source;
    }
    let line = &command[..len];
    if len != 0 {
        if cfg!(feature = "validation-boot") || line.trim_ascii() != b"history" {
            editor.remember();
        }
        let mut prompt = [0u8; LINE_CAPACITY];
        prompt[0] = b'/';
        prompt[1] = b'>';
        prompt[2] = b' ';
        let copy = len.min(LINE_CAPACITY - 3);
        for (target, source) in prompt[3..].iter_mut().zip(line.iter().take(copy)) {
            *target = *source;
        }
        let _ = runtime::console_write(console, &prompt[..3 + copy], runtime::CONSOLE_LINE_PROMPT);
    }
    #[cfg(not(feature = "validation-boot"))]
    match line.trim_ascii() {
        input if parser::job_batch(input).is_some() => {
            use parser::Batch;
            let batch = parser::job_batch(input).unwrap();
            // SAFETY: copy the shell-owned table so no reference overlaps a
            // successful reap that clears a slot. This shell is single threaded.
            let snapshot = unsafe { DATA.jobs };
            let mut collected = 0;
            let action = match batch {
                Batch::Pause => Action::Pause,
                Batch::Resume => Action::Resume,
                Batch::Stop => Action::Stop,
                Batch::Reap => Action::Wait,
            };
            if batch != Batch::Reap {
                for index in 0..2 {
                    let Some(id) = background.id_at(index) else {
                        continue;
                    };
                    pipeline_native::apply(console, background, id, action);
                    collected += 1;
                }
            }
            for job in snapshot.iter().filter(|job| job.id != 0) {
                if batch != Batch::Reap {
                    control_job_id(console, job.id, action);
                    collected += 1;
                    continue;
                }
                // SAFETY: exclusive access to the ABI output field until the
                // synchronous status call completes. No borrow crosses reap.
                let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
                if runtime::process_status(job.handle, status) == process_status_size()
                    && matches!(
                        status.state,
                        runtime::PROCESS_EXITED
                            | runtime::PROCESS_KILLED
                            | runtime::PROCESS_FAULTED
                    )
                {
                    control_job_id(console, job.id, Action::Wait);
                    collected += 1;
                }
            }
            if collected == 0 {
                let _ = runtime::console_write(
                    console,
                    if batch == Batch::Reap {
                        b"no finished jobs"
                    } else {
                        b"no jobs"
                    },
                    runtime::CONSOLE_LINE_STATUS,
                );
            }
            editor.clear_line();
            return;
        }
        b"space" => {
            print_file(console, b"/SPACE.STATUS");
            editor.clear_line();
            return;
        }
        input if input.starts_with(b"inspect ") => {
            if let Some(id) = parse_u64(&input[8..]).filter(|id| *id != 0) {
                list_jobs(console, Some(id));
            } else {
                let _ = runtime::console_write(
                    console,
                    b"job id required",
                    runtime::CONSOLE_LINE_ERROR,
                );
            }
            editor.clear_line();
            return;
        }
        b"history" => {
            for entry in editor.history() {
                let _ = runtime::console_write(console, entry, runtime::CONSOLE_LINE_OUTPUT);
            }
            editor.clear_line();
            return;
        }
        b"history clear" => {
            editor.clear_history();
            editor.clear_line();
            let _ =
                runtime::console_write(console, b"history cleared", runtime::CONSOLE_LINE_STATUS);
            return;
        }
        b"status" | b"uptime" => {
            if let Some(seconds) = runtime::uptime_seconds() {
                write_job_result(
                    console,
                    b"uptime seconds=",
                    seconds,
                    runtime::CONSOLE_LINE_OUTPUT,
                );
            } else {
                let _ = runtime::console_write(
                    console,
                    b"uptime unavailable",
                    runtime::CONSOLE_LINE_ERROR,
                );
            }
            if line.trim_ascii() == b"status" {
                print_working_directory(console);
                print_file(console, b"/STORAGE.STATUS");
                print_file(console, b"/SPACE.STATUS");
                print_file(console, b"/MEMORY.STATUS");
                change_quota(console, supervisor, None);
                list_jobs(console, None);
                pipeline_native::control(console, b"jobs", background);
            }
            editor.clear_line();
            return;
        }
        _ => {}
    }
    #[cfg(not(feature = "validation-boot"))]
    if line == b"perf" || line == b"perfping" || line == b"perfstream" {
        let mut io = PerfIo(console);
        let succeeded = match line {
            b"perfping" => perf::run_ping(&mut io),
            b"perfstream" => perf::run_stream(&mut io),
            _ => perf::run(&mut io),
        };
        perf::Io::mark(
            &mut io,
            if succeeded {
                b"PERF_OK"
            } else {
                b"PERF_FAILED"
            },
        );
        editor.clear_line();
        return;
    }
    #[cfg(not(feature = "validation-boot"))]
    if line == b"perfnet" || line == b"perfudp" || line == b"perftcp" {
        // SAFETY: the synchronous shell command exclusively borrows this ABI
        // data-page field; the editor occupies a distinct field. Compatibility
        // network copy-out admits this page, but not user stack buffers.
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let mut io = PerfNetIo { console, buffer };
        let succeeded = match line {
            b"perfudp" => perf::run_protocol(&mut io, false),
            b"perftcp" => perf::run_protocol(&mut io, true),
            _ => perf::run_network(&mut io),
        };
        perf::NetIo::mark(
            &mut io,
            if succeeded {
                b"PERF_NET_OK"
            } else {
                b"PERF_NET_FAILED"
            },
        );
        editor.clear_line();
        return;
    }
    #[cfg(not(feature = "validation-boot"))]
    if pipeline_native::control(console, line, background) {
        editor.clear_line();
        return;
    }
    if genos_shell::pipeline::has_operators(line) {
        pipeline_native::execute(
            console,
            supervisor,
            line,
            #[cfg(not(feature = "validation-boot"))]
            background,
        );
        editor.clear_line();
        return;
    }
    let parsed = match parser::ParsedLine::new(line) {
        Ok(parsed) => parsed,
        Err(error) => {
            let message: &[u8] = match error {
                parser::ParseError::UnterminatedQuote | parser::ParseError::TrailingEscape => {
                    static_text!(b"malformed command quoting")
                }
                _ => static_text!(b"command exceeds parser limits"),
            };
            let _ = runtime::console_write(console, message, runtime::CONSOLE_LINE_ERROR);
            editor.clear_line();
            return;
        }
    };
    match parsed.command() {
        Command::Empty => {}
        Command::Exit(code) => runtime::exit(code),
        Command::Power(action) => {
            let _ = runtime::power(supervisor, action);
            let _ = runtime::console_write(
                console,
                static_text!(b"power request denied"),
                runtime::CONSOLE_LINE_ERROR,
            );
        }
        Command::Source(path) => run_script(
            console,
            path,
            false,
            #[cfg(not(feature = "validation-boot"))]
            Some(background),
        ),
        Command::Help => {
            for line in HELP {
                if runtime::console_write(console, line, runtime::CONSOLE_LINE_OUTPUT)
                    != line.len() as u64
                {
                    break;
                }
            }
        }
        Command::Uname => {
            let _ = runtime::console_write(console, UNAME, runtime::CONSOLE_LINE_OUTPUT);
        }
        Command::Net => network_status(console),
        Command::Ping(target) => network_tool(console, target, None, None),
        Command::Dns {
            kind,
            hostname,
            server,
        } => network_tool(console, hostname, server, Some(kind)),
        Command::Mem => {
            print_file(console, b"/MEMORY.STATUS");
        }
        Command::Clear => {
            let _ = runtime::console_clear(console);
        }
        Command::Echo(text) => {
            let _ = runtime::console_write(console, text, runtime::CONSOLE_LINE_OUTPUT);
        }
        Command::Pwd => {
            print_working_directory(console);
        }
        Command::Cd(path) => {
            change_directory(console, path);
        }
        Command::Ls(path) => list_directory(console, path),
        Command::Cat(path) => {
            print_file(console, path);
        }
        Command::Stat(path) => stat_path(console, path),
        Command::FileTool {
            operation,
            path,
            argument,
            line,
        } => {
            let supported = runtime::check_compatibility(
                runtime::ABI_VERSION,
                runtime::IMAGE_LAYOUT_VERSION,
                runtime::FEATURE_FILE_TOOLS,
            ) == 0;
            let succeeded = supported && runtime::file_tool(operation, path, argument, line) == 0;
            let message: &[u8] = if succeeded {
                b"file tool saved"
            } else {
                static_text!(b"file tool failed; unchanged or storage quarantined")
            };
            let kind = if succeeded {
                runtime::CONSOLE_LINE_STATUS
            } else {
                runtime::CONSOLE_LINE_ERROR
            };
            let _ = runtime::console_write(console, message, kind);
        }
        Command::Touch(path) => {
            touch_file(console, path);
        }
        Command::Write { path, text, append } => {
            if path.is_empty() || text.is_empty() {
                let usage: &[u8] = if append {
                    static_text!(b"usage: append /USER/FILE TEXT")
                } else {
                    static_text!(b"usage: write /USER/FILE TEXT")
                };
                let _ = runtime::console_write(console, usage, runtime::CONSOLE_LINE_ERROR);
            } else {
                change_file(console, path, text, !append);
            }
        }
        Command::Mkdir(path) => mutate_namespace(console, path, true),
        Command::Remove(path) => mutate_namespace(console, path, false),
        Command::RunInit { hold } => launch_job(
            console,
            supervisor,
            if hold {
                runtime::PROCESS_MODE_HOLD
            } else {
                runtime::PROCESS_MODE_NORMAL
            },
            None,
        ),
        Command::Run { program, argument } => launch_job(
            console,
            supervisor,
            runtime::PROCESS_MODE_NORMAL,
            Some((program, argument)),
        ),
        Command::Ps => list_jobs(console, None),
        Command::Quota(limit) => change_quota(console, supervisor, limit),
        Command::Kill(id) => control_job(console, id, Action::Kill),
        Command::Wait(id) => control_job(console, id, Action::Wait),
        Command::Unknown => {
            let _ = runtime::console_write(console, UNKNOWN, runtime::CONSOLE_LINE_ERROR);
        }
    }
    editor.clear_line();
}

#[cfg(not(feature = "validation-boot"))]
type Pumps<'a, 'b> = Option<&'a mut genos_shell::pipeline_run::Table<'b, pipeline_native::Native>>;

struct ScriptHost<'a, 'b> {
    #[cfg(not(feature = "validation-boot"))]
    pumps: Pumps<'a, 'b>,
    #[cfg(feature = "validation-boot")]
    _marker: core::marker::PhantomData<&'b ()>,
    console: u64,
    path: &'a [u8],
}

impl Host for ScriptHost<'_, '_> {
    fn open(&mut self, path: &[u8]) -> Result<u64, ErrorKind> {
        // The ABI intentionally does not distinguish missing from exhaustion.
        // Establish optional startup absence by a successful directory scan.
        if path.eq_ignore_ascii_case(script::STARTUP_PATH) {
            let directory = runtime::open_file(b"/USER");
            if handle_error(directory) {
                return Err(ErrorKind::Open);
            }
            let found = (|| {
                for cursor in 0..=64 {
                    // SAFETY: the shell thread exclusively owns the ABI-page
                    // entry for this synchronous syscall; no reference escapes.
                    let entry = unsafe { &mut *addr_of_mut!(DATA.directory_entry) };
                    let count = runtime::read_directory(directory, cursor, entry);
                    if count == 0 {
                        return Ok(false);
                    }
                    if count != core::mem::size_of::<runtime::UserDirectoryEntry>() as u64
                        || entry.name_length == 0
                        || entry.name_length > runtime::DIRECTORY_NAME_MAX as u64
                    {
                        return Err(ErrorKind::Read);
                    }
                    if entry.name[..entry.name_length as usize].eq_ignore_ascii_case(b"STARTUP.SH")
                    {
                        return Ok(true);
                    }
                }
                Err(ErrorKind::Read)
            })();
            let closed = runtime::close_handle(directory);
            if closed != 0 {
                return Err(ErrorKind::Close);
            }
            if !found? {
                return Err(ErrorKind::Missing);
            }
        }
        let handle = runtime::open_file(path);
        if handle_error(handle) {
            Err(ErrorKind::Open)
        } else {
            Ok(handle)
        }
    }

    fn read(&mut self, handle: u64, bytes: &mut [u8]) -> Result<usize, ErrorKind> {
        // SAFETY: exclusive synchronous access to the mapped ABI copy-out page.
        // Interpreter snapshots live on the stack and cannot receive syscalls.
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let count = runtime::read_handle(handle, buffer);
        if count > bytes.len() as u64 || count > buffer.len() as u64 {
            return Err(ErrorKind::Read);
        }
        let count = count as usize;
        bytes[..count].copy_from_slice(&buffer[..count]);
        Ok(count)
    }

    fn close(&mut self, handle: u64) -> Result<(), ErrorKind> {
        if runtime::close_handle(handle) == 0 {
            Ok(())
        } else {
            Err(ErrorKind::Close)
        }
    }

    fn command(&mut self, command: Command<'_>) -> u8 {
        #[cfg(not(feature = "validation-boot"))]
        if let Some(table) = self.pumps.as_deref_mut() {
            table.advance();
        }
        match command {
            Command::Echo(text) => u8::from(
                runtime::console_write(self.console, text, runtime::CONSOLE_LINE_OUTPUT)
                    != text.len() as u64,
            ),
            Command::Pwd => print_working_directory(self.console),
            Command::Cd(path) => change_directory(self.console, path),
            Command::Cat(path) => print_file(self.console, path),
            Command::Touch(path) => touch_file(self.console, path),
            Command::Write { path, text, append } => change_file(self.console, path, text, !append),
            _ => 1,
        }
    }

    fn failed_command(&mut self, line: usize) {
        let _ = runtime::console_write(self.console, self.path, runtime::CONSOLE_LINE_ERROR);
        script_error(
            self.console,
            script::Error {
                line,
                kind: ErrorKind::Command,
            },
        );
    }
}

fn script_error(console: u64, error: script::Error) {
    let mut output = [0; LINE_CAPACITY];
    let mut len = 0;
    append(&mut output, &mut len, b"script line ");
    append_u64(&mut output, &mut len, error.line as u64);
    append(&mut output, &mut len, b": ");
    append(&mut output, &mut len, error.kind.message());
    let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_ERROR);
}

fn run_script(
    console: u64,
    path: &[u8],
    startup: bool,
    #[cfg(not(feature = "validation-boot"))] pumps: Pumps<'_, '_>,
) {
    let mut host = ScriptHost {
        console,
        path,
        #[cfg(not(feature = "validation-boot"))]
        pumps,
        #[cfg(feature = "validation-boot")]
        _marker: core::marker::PhantomData,
    };
    let result = if startup {
        script::run_startup(&mut host)
    } else {
        script::run_file(&mut host, path, false)
    };
    if let Err(error) = result {
        let _ = runtime::console_write(console, path, runtime::CONSOLE_LINE_ERROR);
        script_error(console, error);
    } else if !startup {
        let mut output = [0; LINE_CAPACITY];
        let mut len = 0;
        append(&mut output, &mut len, b"script status=");
        append_u64(&mut output, &mut len, result.unwrap_or(1) as u64);
        let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_STATUS);
    }
}

/// The shell owns these ABI-page fields exclusively until the synchronous
/// command finishes. The shared exchange adapter closes on every outcome.
fn network_tool(
    console: u64,
    hostname: &[u8],
    server: Option<(&[u8], &[u8])>,
    kind: Option<genos_shell::dns::RecordType>,
) {
    use genos_shell::{diagnostics, dns};
    // SAFETY: one shell thread owns the ABI data page; neither field is used by
    // another command while this command is waiting on its owned socket.
    let (config, buffer) = unsafe {
        (
            &mut *addr_of_mut!(DATA.network_config),
            &mut *addr_of_mut!(DATA.file_buffer),
        )
    };
    let endpoint = if kind.is_none() {
        diagnostics::ipv4(hostname).map(|address| (address, runtime::ICMP_ECHO_PORT))
    } else if let Some((address, port)) = server {
        diagnostics::ipv4(address).zip(diagnostics::port(port))
    } else {
        Some((0, 53))
    };
    let message: &[u8] = if let Some((mut address, port)) = endpoint {
        if kind.is_some() && !dns::valid_hostname(hostname) {
            b"dns invalid hostname"
        } else if runtime::network_config(config)
            != core::mem::size_of::<runtime::UserNetworkConfig>() as u64
        {
            b"network unavailable"
        } else if let Some(kind) = kind {
            if address == 0 {
                address = config.dns;
            }
            // Wrapping shell-local transaction tags distinguish consecutive
            // commands; they are not DNS authentication or a source of entropy.
            static mut QUERY_ID: u16 = 0;
            // SAFETY: only this single shell thread accesses QUERY_ID.
            let id = unsafe {
                QUERY_ID = QUERY_ID.wrapping_add(1);
                QUERY_ID
            };
            match dns::lookup_at(address, port, hostname, id, kind, buffer) {
                Ok(answer) => {
                    dns_answer(console, &answer);
                    return;
                }
                Err(dns::LookupError::InvalidName) => b"dns invalid hostname",
                Err(dns::LookupError::MalformedResponse) => b"dns invalid response",
                Err(_) => b"dns no response",
            }
        } else {
            let payload = b"GENOS-C2-ECHO";
            buffer[..payload.len()].copy_from_slice(payload);
            if dns::exchange(
                runtime::SOCKET_PROTOCOL_ICMP_ECHO,
                address,
                port,
                payload.len(),
                buffer,
            ) == Ok(payload.len())
                && &buffer[..payload.len()] == payload
            {
                b"ping reply"
            } else {
                b"ping no reply"
            }
        }
    } else {
        b"invalid network endpoint"
    };
    let _ = runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS);
}

#[inline(always)]
fn dns_answer(console: u64, answer: &genos_shell::dns::Address) {
    let mut output = [0; LINE_CAPACITY];
    let mut len = 0;
    if answer.len == 16 {
        output[..9].copy_from_slice(b"dns AAAA ");
        let _ = genos_shell::diagnostics::format_ipv6(&answer.bytes, &mut output[9..]);
        len = 48;
    } else {
        append(&mut output, &mut len, b"dns A ");
        for (index, byte) in answer.bytes[..4].iter().enumerate() {
            if index != 0 {
                append(&mut output, &mut len, b".");
            }
            append_u64(&mut output, &mut len, u64::from(*byte));
        }
    }
    let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_OUTPUT);
}

fn network_status(console: u64) {
    let config = unsafe { &mut *addr_of_mut!(DATA.network_config) };
    let result = runtime::network_config(config);
    let message: &[u8] = if result == core::mem::size_of::<runtime::UserNetworkConfig>() as u64 {
        static_text!(b"network online - DHCP configuration available")
    } else {
        static_text!(b"network unavailable")
    };
    let _ = runtime::console_write(console, message, runtime::CONSOLE_LINE_OUTPUT);
}

#[cfg(feature = "validation-boot")]
fn prove_process_control(supervisor: u64) -> bool {
    let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
    if runtime::process_launch(
        supervisor ^ 1,
        runtime::PROCESS_IMAGE_INIT,
        runtime::PROCESS_MODE_HOLD,
    ) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }
    let handle = runtime::process_launch(
        supervisor,
        runtime::PROCESS_IMAGE_INIT,
        runtime::PROCESS_MODE_HOLD,
    );
    if handle_error(handle)
        || runtime::process_status(handle ^ 1, status) != runtime::ERROR_INVALID_ARGUMENT
        || runtime::process_status(handle, status) != process_status_size()
        || status.state == runtime::PROCESS_EXITED
        || status.state == runtime::PROCESS_FAULTED
        || status.state == runtime::PROCESS_KILLED
        || runtime::process_reap(handle, status) != runtime::ERROR_UNAVAILABLE
        || runtime::process_kill(handle) != 0
        || runtime::process_status(handle, status) != process_status_size()
        || status.state != runtime::PROCESS_KILLED
        || status.exit_code != 137
        || runtime::process_reap(handle, status) != process_status_size()
        || runtime::process_status(handle, status) != runtime::ERROR_INVALID_ARGUMENT
    {
        return false;
    }
    true
}

// Keep quota negotiation and its fixed-size response off command dispatch's
// register-heavy path. The admitted quota is one decimal digit (0 through 8).
#[inline(never)]
fn change_quota(console: u64, supervisor: u64, limit: Option<u64>) {
    let supported = runtime::check_compatibility(
        runtime::ABI_VERSION,
        runtime::IMAGE_LAYOUT_VERSION,
        runtime::FEATURE_PROCESS_QUOTA,
    ) == 0;
    let result = if supported {
        runtime::process_quota(supervisor, limit)
    } else {
        runtime::ERROR_UNAVAILABLE
    };
    if result > runtime::PROCESS_HANDLE_CAPACITY {
        let _ = runtime::console_write(console, b"quota rejected", runtime::CONSOLE_LINE_ERROR);
    } else {
        let mut output = *b"child quota=0";
        output[12] += result as u8;
        let _ = runtime::console_write(console, &output, runtime::CONSOLE_LINE_OUTPUT);
    }
}

fn launch_job(console: u64, supervisor: u64, mode: u64, native: Option<(&[u8], &[u8])>) {
    // SAFETY: this single shell thread owns the job records. Timer returns
    // update only DATA.header; no shared job reference survives a local mutation.
    let jobs = unsafe { &*addr_of!(DATA.jobs) };
    let id = unsafe { read_volatile(addr_of!(DATA.next_job_id)) };
    let slot = jobs.iter().position(|job| job.id == 0 && id != 0);
    let Some(slot) = slot else {
        let _ = runtime::console_write(console, b"job table full", runtime::CONSOLE_LINE_ERROR);
        return;
    };
    let handle = if let Some((program, argument)) = native {
        let executable = runtime::executable_open(program);
        if handle_error(executable) {
            let message: &[u8] = if executable == runtime::ERROR_UNSUPPORTED_VERSION {
                b"unsupported ABI"
            } else {
                static_text!(b"program unavailable")
            };
            let _ = runtime::console_write(console, message, runtime::CONSOLE_LINE_ERROR);
            return;
        }
        let result = runtime::native_spawn(supervisor, executable, argument);
        let _ = runtime::close_handle(executable);
        result
    } else {
        runtime::process_launch(supervisor, runtime::PROCESS_IMAGE_INIT, mode)
    };
    if handle_error(handle) {
        let _ = runtime::console_write(
            console,
            static_text!(b"process launch failed"),
            runtime::CONSOLE_LINE_ERROR,
        );
        return;
    }
    unsafe {
        DATA.next_job_id = id.checked_add(1).unwrap_or(0);
        DATA.jobs[slot] = Job { id, handle };
    }
    let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
    let mut output = [0u8; LINE_CAPACITY];
    let mut len = 0usize;
    append(&mut output, &mut len, b"job ");
    append_u64(&mut output, &mut len, id);
    if runtime::process_status(handle, status) == process_status_size() {
        append(&mut output, &mut len, b" started task=");
        append_u64(&mut output, &mut len, status.task_id);
        append(&mut output, &mut len, b" pid=");
        append_u64(&mut output, &mut len, status.runtime_pid);
    } else {
        append(&mut output, &mut len, static_text!(b" started"));
    }
    let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_STATUS);
}

fn list_jobs(console: u64, selected: Option<u64>) {
    let mut any = false;
    // SAFETY: this single shell thread owns the job records. Timer returns
    // update only DATA.header; no shared job reference survives a local mutation.
    let jobs = unsafe { &*addr_of!(DATA.jobs) };
    for job in jobs.iter().filter(|job| job.id != 0) {
        if selected.is_some_and(|id| id != job.id) {
            continue;
        }
        any = true;
        let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
        let result = runtime::process_status(job.handle, status);
        let mut output = [0u8; LINE_CAPACITY];
        let mut len = 0usize;
        append(&mut output, &mut len, b"job ");
        append_u64(&mut output, &mut len, job.id);
        if result == process_status_size() {
            append(&mut output, &mut len, b" task=");
            append_u64(&mut output, &mut len, status.task_id);
            append(&mut output, &mut len, b" pid=");
            append_u64(&mut output, &mut len, status.runtime_pid);
            append(&mut output, &mut len, b" ");
            append(&mut output, &mut len, process_state(status.state));
            append_exit_status(&mut output, &mut len, status);
            #[cfg(not(feature = "validation-boot"))]
            if selected.is_some() {
                append(&mut output, &mut len, b" preemptions=");
                append_u64(&mut output, &mut len, status.preemptions);
            }
        } else {
            append(&mut output, &mut len, b" unavailable");
        }
        let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_OUTPUT);
    }
    if !any {
        #[cfg(not(feature = "validation-boot"))]
        if selected.is_some() {
            let _ = runtime::console_write(console, b"job not found", runtime::CONSOLE_LINE_ERROR);
            return;
        }
        let _ = runtime::console_write(console, b"no jobs", runtime::CONSOLE_LINE_OUTPUT);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Kill,
    Wait,
    #[cfg(not(feature = "validation-boot"))]
    Pause,
    #[cfg(not(feature = "validation-boot"))]
    Resume,
    #[cfg(not(feature = "validation-boot"))]
    Stop,
    #[cfg(not(feature = "validation-boot"))]
    WaitFor(u64),
}

fn control_job(console: u64, argument: &[u8], action: Action) {
    let Some(id) = parse_u64(argument) else {
        let _ = runtime::console_write(console, b"job id required", runtime::CONSOLE_LINE_ERROR);
        return;
    };
    control_job_id(console, id, action);
}

fn control_job_id(console: u64, id: u64, action: Action) {
    process_control(
        console,
        id,
        action,
        #[cfg(not(feature = "validation-boot"))]
        None,
    );
}

fn process_control(
    console: u64,
    id: u64,
    action: Action,
    #[cfg(not(feature = "validation-boot"))] mut pumps: Pumps<'_, '_>,
) {
    let reap = action == Action::Wait;
    #[cfg(not(feature = "validation-boot"))]
    let reap = reap || matches!(action, Action::Stop | Action::WaitFor(_));
    // SAFETY: this single shell thread owns the job records. Timer returns
    // update only DATA.header; no shared job reference survives a local mutation.
    let jobs = unsafe { &*addr_of!(DATA.jobs) };
    let slot = jobs.iter().position(|job| job.id != 0 && job.id == id);
    let Some(slot) = slot else {
        let _ = runtime::console_write(console, b"job not found", runtime::CONSOLE_LINE_ERROR);
        return;
    };
    let handle = unsafe { DATA.jobs[slot].handle };
    #[cfg(not(feature = "validation-boot"))]
    if matches!(action, Action::Pause | Action::Resume) {
        let paused = action == Action::Pause;
        if runtime::check_compatibility(
            runtime::ABI_VERSION,
            runtime::IMAGE_LAYOUT_VERSION,
            runtime::FEATURE_PROCESS_PAUSE,
        ) == 0
            && runtime::process_pause(handle, paused) == 0
        {
            let prefix: &[u8] = if paused {
                b"paused job "
            } else {
                b"resumed job "
            };
            write_job_result(console, prefix, id, runtime::CONSOLE_LINE_STATUS);
        } else {
            let _ = runtime::console_write(
                console,
                b"job finished or unavailable",
                runtime::CONSOLE_LINE_ERROR,
            );
        }
        return;
    }
    #[cfg(not(feature = "validation-boot"))]
    if action == Action::Stop {
        // The owner handle remains valid until reap. A child can finish
        // before kill, in which case reap preserves its actual exit status.
        match runtime::process_kill(handle) {
            0 | runtime::ERROR_UNAVAILABLE => {}
            _ => {
                let _ = runtime::console_write(
                    console,
                    b"job control failed",
                    runtime::CONSOLE_LINE_ERROR,
                );
                return;
            }
        }
    }
    let result = if reap {
        // SAFETY: the shell is single threaded. Each synchronous call releases
        // the shared ABI field before any pipeline can use it between retries.
        let try_reap =
            || runtime::process_reap(handle, unsafe { &mut *addr_of_mut!(DATA.process_status) });
        #[cfg(not(feature = "validation-boot"))]
        let mut remaining = if let Action::WaitFor(ticks) = action {
            ticks
        } else {
            0
        };
        #[cfg(not(feature = "validation-boot"))]
        let result = loop {
            let code = try_reap();
            if code != runtime::ERROR_UNAVAILABLE || remaining == 0 {
                break code;
            }
            if runtime::sleep(1) != 0 {
                break code;
            }
            if let Some(table) = pumps.as_deref_mut() {
                table.advance();
            }
            remaining -= 1;
        };
        #[cfg(feature = "validation-boot")]
        let result = try_reap();
        result
    } else {
        runtime::process_kill(handle)
    };
    if reap && result == process_status_size() {
        unsafe { DATA.jobs[slot] = Job::empty() };
        let status = unsafe { &*addr_of!(DATA.process_status) };
        let mut output = [0u8; LINE_CAPACITY];
        let mut len = 0;
        append(&mut output, &mut len, b"reaped job ");
        append_u64(&mut output, &mut len, id);
        append(&mut output, &mut len, b" ");
        append(&mut output, &mut len, process_state(status.state));
        append_exit_status(&mut output, &mut len, status);
        let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_STATUS);
    } else if !reap && result == 0 {
        write_job_result(console, b"killed job ", id, runtime::CONSOLE_LINE_STATUS);
    } else if result == runtime::ERROR_UNAVAILABLE {
        let text = if reap {
            static_text!(b"job still running") as &[u8]
        } else {
            static_text!(b"job already finished")
        };
        let _ = runtime::console_write(console, text, runtime::CONSOLE_LINE_ERROR);
    } else {
        let _ = runtime::console_write(
            console,
            static_text!(b"job control failed"),
            runtime::CONSOLE_LINE_ERROR,
        );
    }
}

fn write_job_result(console: u64, prefix: &[u8], id: u64, kind: u64) {
    let mut output = [0u8; LINE_CAPACITY];
    let mut len = 0usize;
    append(&mut output, &mut len, prefix);
    append_u64(&mut output, &mut len, id);
    let _ = runtime::console_write(console, &output[..len], kind);
}

// Exit codes are meaningful only after termination; live jobs retain their
// lifecycle state without displaying the status structure's placeholder code.
fn append_exit_status(
    output: &mut [u8; LINE_CAPACITY],
    len: &mut usize,
    status: &runtime::UserProcessStatus,
) {
    if matches!(
        status.state,
        runtime::PROCESS_EXITED | runtime::PROCESS_FAULTED | runtime::PROCESS_KILLED
    ) {
        append(output, len, b" status=");
        append_u64(output, len, status.exit_code);
    }
}

fn process_status_size() -> u64 {
    core::mem::size_of::<runtime::UserProcessStatus>() as u64
}

fn process_state(state: u64) -> &'static [u8] {
    match state {
        runtime::PROCESS_PAUSED => b"paused",
        runtime::PROCESS_READY => b"ready",
        runtime::PROCESS_SLEEPING => b"sleeping",
        runtime::PROCESS_WAITING => b"waiting",
        runtime::PROCESS_EXITED => b"exited",
        runtime::PROCESS_FAULTED => b"fault",
        runtime::PROCESS_KILLED => b"killed",
        _ => b"unknown",
    }
}

fn parse_u64(bytes: &[u8]) -> Option<u64> {
    parser::decimal(genos_shell::pipeline::trim(bytes)).filter(|id| *id != 0)
}

#[cfg(feature = "validation-boot")]
fn prove_file_mutation(console: u64) -> bool {
    let existing = file_quota_probe::open_file(MUTATION_PROOF_PATH);
    let restored = if !handle_error(existing) {
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let count = file_quota_probe::read_handle(existing, buffer);
        let restored = count == MUTATION_PROOF_EXPECTED.len() as u64
            && &buffer[..count as usize] == MUTATION_PROOF_EXPECTED
            && file_quota_probe::close_handle(existing) == 0;
        if !restored {
            return false;
        }
        true
    } else if existing == runtime::ERROR_UNAVAILABLE {
        false
    } else {
        return false;
    };
    let handle = file_quota_probe::open_file_with_rights(
        MUTATION_PROOF_PATH,
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
    );
    if handle_error(handle) {
        return false;
    }
    let mutated = file_quota_probe::truncate_handle(handle) == 0
        && file_quota_probe::write_handle(handle, MUTATION_PROOF_FIRST)
            == MUTATION_PROOF_FIRST.len() as u64;
    let closed = file_quota_probe::close_handle(handle) == 0;
    if !mutated || !closed {
        return false;
    }
    let handle = file_quota_probe::open_file_with_rights(
        MUTATION_PROOF_PATH,
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
    );
    if handle_error(handle) {
        return false;
    }
    let appended = advance_to_end(handle)
        && file_quota_probe::write_handle(handle, MUTATION_PROOF_APPEND)
            == MUTATION_PROOF_APPEND.len() as u64;
    let closed = file_quota_probe::close_handle(handle) == 0;
    if !appended || !closed {
        return false;
    }
    let handle = file_quota_probe::open_file(MUTATION_PROOF_PATH);
    if handle_error(handle) {
        return false;
    }
    if file_quota_probe::truncate_handle(handle) != runtime::ERROR_INVALID_ARGUMENT {
        let _ = file_quota_probe::close_handle(handle);
        return false;
    }
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let count = file_quota_probe::read_handle(handle, buffer);
    let verified = count == MUTATION_PROOF_EXPECTED.len() as u64
        && &buffer[..count as usize] == MUTATION_PROOF_EXPECTED;
    let closed = file_quota_probe::close_handle(handle) == 0;
    let message: &[u8] = if restored {
        static_text!(b"durable file restored") as &[u8]
    } else {
        static_text!(b"durable file committed")
    };
    verified
        && closed
        && runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            == message.len() as u64
}

#[cfg(feature = "validation-boot")]
fn prove_unavailable_storage(console: u64) -> bool {
    prove_storage_denial(console, true)
}

#[cfg(feature = "validation-boot")]
fn prove_storage_denial(console: u64, require_empty: bool) -> bool {
    // A corrupt/unavailable persistent volume must never acknowledge a
    // /USER mutation as a volatile fallback. Probe both kinds of authority.
    if (require_empty
        && file_quota_probe::open_file(MUTATION_PROOF_PATH) != runtime::ERROR_UNAVAILABLE)
        || file_quota_probe::open_file_with_rights(
            MUTATION_PROOF_PATH,
            runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
        ) != runtime::ERROR_UNAVAILABLE
        || file_quota_probe::open_file_with_rights(
            b"/USER",
            runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_MANAGE,
        ) != runtime::ERROR_UNAVAILABLE
    {
        return false;
    }
    let parent = file_quota_probe::open_file(b"/USER");
    if handle_error(parent) {
        return false;
    }
    let denied = runtime::create_directory(parent, NAMESPACE_PROOF_DIRECTORY)
        == runtime::ERROR_INVALID_ARGUMENT
        && file_quota_probe::remove_path(parent, b"SHELL.TXT") == runtime::ERROR_INVALID_ARGUMENT;
    // SAFETY: no other startup operation holds this process-local output
    // buffer, and read_directory copies only its bounded ABI structure.
    let entry = unsafe { &mut *addr_of_mut!(DATA.directory_entry) };
    let unchanged = !require_empty || runtime::read_directory(parent, 0, entry) == 0;
    let closed = file_quota_probe::close_handle(parent) == 0;
    let message: &[u8] = if require_empty {
        static_text!(b"storage unavailable mutations denied")
    } else {
        static_text!(b"storage quarantine mutations denied")
    };
    denied
        && unchanged
        && closed
        && (!require_empty
            || file_quota_probe::open_file(MUTATION_PROOF_PATH) == runtime::ERROR_UNAVAILABLE)
        && prove_session_file_readable()
        && runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            == message.len() as u64
}

#[cfg(feature = "validation-boot")]
#[inline(never)]
fn prove_read_only_storage(console: u64) -> bool {
    let handle = file_quota_probe::open_file(MUTATION_PROOF_PATH);
    if handle_error(handle) {
        return false;
    }
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let count = file_quota_probe::read_handle(handle, buffer);
    let restored = count == MUTATION_PROOF_EXPECTED.len() as u64
        && &buffer[..count as usize] == MUTATION_PROOF_EXPECTED
        && file_quota_probe::close_handle(handle) == 0;
    if !restored {
        return false;
    }

    let writable = file_quota_probe::open_file_with_rights(
        MUTATION_PROOF_PATH,
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
    );
    let manageable = file_quota_probe::open_file_with_rights(
        b"/USER",
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_MANAGE,
    );
    let message = static_text!(b"durable file restored read-only");
    writable == runtime::ERROR_UNAVAILABLE
        && manageable == runtime::ERROR_UNAVAILABLE
        && runtime::console_write(console, message, runtime::CONSOLE_LINE_STATUS)
            == message.len() as u64
}

#[cfg(feature = "validation-boot")]
#[inline(never)]
fn prove_namespace_mutation() -> bool {
    let parent = file_quota_probe::open_file_with_rights(
        b"/USER",
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_MANAGE,
    );
    if handle_error(parent) {
        return false;
    }
    let stat = unsafe { &mut *addr_of_mut!(DATA.file_stat) };
    let valid_parent = file_quota_probe::stat_handle(parent, stat)
        == core::mem::size_of::<runtime::UserFileStat>() as u64
        && stat.kind == runtime::FILE_KIND_DIRECTORY
        && stat.rights & runtime::FILE_RIGHT_MANAGE != 0;
    let proved = valid_parent
        && runtime::create_directory(parent ^ 1, NAMESPACE_PROOF_DIRECTORY)
            == runtime::ERROR_INVALID_ARGUMENT
        && runtime::create_directory(parent, NAMESPACE_PROOF_DIRECTORY) == 0
        && file_quota_probe::remove_path(parent, NAMESPACE_PROOF_DIRECTORY) == 0
        && file_quota_probe::remove_path(parent, NAMESPACE_PROOF_DIRECTORY)
            == runtime::ERROR_UNAVAILABLE;
    let closed = file_quota_probe::close_handle(parent) == 0;
    proved && closed
}

fn stat_path(console: u64, path: &[u8]) {
    let handle = if path.is_empty() {
        runtime::ERROR_INVALID_ARGUMENT
    } else {
        runtime::open_file(path)
    };
    if handle_error(handle) {
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    }
    let stat = unsafe { &mut *addr_of_mut!(DATA.file_stat) };
    if runtime::stat_handle(handle, stat) != core::mem::size_of::<runtime::UserFileStat>() as u64 {
        let _ = runtime::close_handle(handle);
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    }
    let mut output = [0u8; LINE_CAPACITY];
    let mut len = 0usize;
    append(&mut output, &mut len, path);
    append(
        &mut output,
        &mut len,
        if stat.kind == runtime::FILE_KIND_DIRECTORY {
            b" dir "
        } else {
            b" file "
        },
    );
    append_u64(&mut output, &mut len, stat.size);
    append(&mut output, &mut len, b" B");
    let closed = runtime::close_handle(handle) == 0;
    if closed {
        let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_OUTPUT);
    } else {
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
    }
}

fn mutate_namespace(console: u64, path: &[u8], create: bool) {
    let Some((parent_path, name)) = split_parent(path) else {
        let _ = runtime::console_write(console, MUTATION_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    };
    let parent = runtime::open_file_with_rights(
        parent_path,
        runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_MANAGE,
    );
    if handle_error(parent) {
        let _ = runtime::console_write(console, MUTATION_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    }
    let result = if create {
        runtime::create_directory(parent, name)
    } else {
        runtime::remove_path(parent, name)
    };
    let closed = runtime::close_handle(parent) == 0;
    if result == 0 && closed {
        let status = if create {
            static_text!(b"directory created") as &[u8]
        } else {
            b"path removed"
        };
        let _ = runtime::console_write(console, status, runtime::CONSOLE_LINE_STATUS);
    } else {
        let _ = runtime::console_write(console, MUTATION_ERROR, runtime::CONSOLE_LINE_ERROR);
    }
}

fn split_parent(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let Some(slash) = path.iter().rposition(|byte| *byte == b'/') else {
        return (!path.is_empty()).then_some((b"." as &[u8], path));
    };
    let name = path.get(slash + 1..)?;
    if name.is_empty() {
        return None;
    }
    let parent = if slash == 0 {
        b"/" as &[u8]
    } else {
        &path[..slash]
    };
    Some((parent, name))
}

fn touch_file(console: u64, path: &[u8]) -> u8 {
    let handle = if path.is_empty() {
        runtime::ERROR_INVALID_ARGUMENT
    } else {
        runtime::open_file_with_rights(path, runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE)
    };
    if handle_error(handle) || runtime::close_handle(handle) != 0 {
        let _ = runtime::console_write(console, MUTATION_ERROR, runtime::CONSOLE_LINE_ERROR);
        1
    } else {
        u8::from(
            runtime::console_write(
                console,
                static_text!(b"file touched"),
                runtime::CONSOLE_LINE_STATUS,
            ) != 12,
        )
    }
}

fn change_file(console: u64, path: &[u8], text: &[u8], truncate: bool) -> u8 {
    let handle = if path.is_empty() {
        runtime::ERROR_INVALID_ARGUMENT
    } else {
        runtime::open_file_with_rights(path, runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE)
    };
    if handle_error(handle) {
        let _ = runtime::console_write(console, MUTATION_ERROR, runtime::CONSOLE_LINE_ERROR);
        return 1;
    }
    let prepared = if truncate {
        runtime::truncate_handle(handle) == 0
    } else {
        advance_to_end(handle)
    };
    let written = prepared && runtime::write_handle(handle, text) == text.len() as u64;
    let closed = runtime::close_handle(handle) == 0;
    if written && closed {
        let status = if truncate {
            static_text!(b"file written") as &[u8]
        } else {
            static_text!(b"file appended") as &[u8]
        };
        u8::from(
            runtime::console_write(console, status, runtime::CONSOLE_LINE_STATUS)
                != status.len() as u64,
        )
    } else {
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
        1
    }
}

fn advance_to_end(handle: u64) -> bool {
    for _ in 0..=MAX_FILE_READS {
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let count = runtime::read_handle(handle, buffer);
        if handle_error(count) {
            return false;
        }
        if count == 0 {
            return true;
        }
    }
    false
}

fn list_directory(console: u64, path: &[u8]) {
    if path.is_empty() {
        let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    }
    let handle = runtime::open_file(path);
    if handle_error(handle) {
        let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
        return;
    }
    let mut cursor = 0u64;
    loop {
        let entry = unsafe { &mut *addr_of_mut!(DATA.directory_entry) };
        let result = runtime::read_directory(handle, cursor, entry);
        if result == 0 {
            break;
        }
        if result != core::mem::size_of::<runtime::UserDirectoryEntry>() as u64
            || entry.name_length == 0
            || entry.name_length as usize > runtime::DIRECTORY_NAME_MAX
        {
            let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
            break;
        }
        let mut output = [0u8; LINE_CAPACITY];
        let name_len = entry.name_length as usize;
        for (target, source) in output.iter_mut().zip(entry.name.iter().take(name_len)) {
            *target = *source;
        }
        let mut len = name_len;
        if entry.kind == runtime::FILE_KIND_DIRECTORY && len < output.len() {
            output[len] = b'/';
            len += 1;
        } else if entry.kind == runtime::FILE_KIND_REGULAR {
            append(&mut output, &mut len, b"  ");
            append_u64(&mut output, &mut len, entry.size);
            append(&mut output, &mut len, b" B");
        }
        let _ = runtime::console_write(console, &output[..len], runtime::CONSOLE_LINE_OUTPUT);
        cursor = cursor.saturating_add(1);
    }
    let _ = runtime::close_handle(handle);
}

fn print_file(console: u64, path: &[u8]) -> u8 {
    let handle = runtime::open_file(path);
    if handle_error(handle) {
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
        return 1;
    }
    let mut output = [0u8; LINE_CAPACITY];
    let mut length = 0;
    let mut status = 0;
    // GenOS files are bounded; the extra read establishes EOF at the limit.
    for iteration in 0..=MAX_FILE_READS {
        // SAFETY: the shell thread exclusively owns this ABI-page copy-out buffer.
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let count = runtime::read_handle(handle, buffer);
        if count > buffer.len() as u64 || (iteration == MAX_FILE_READS && count != 0) {
            status = 1;
            break;
        }
        for &byte in &buffer[..count as usize] {
            if byte == b'\n' || length == output.len() {
                if length != 0 {
                    status |= u8::from(
                        runtime::console_write(
                            console,
                            &output[..length],
                            runtime::CONSOLE_LINE_OUTPUT,
                        ) != length as u64,
                    );
                    length = 0;
                }
                if byte == b'\n' {
                    continue;
                }
            }
            output[length] = byte;
            length += 1;
        }
        if count == 0 {
            if length != 0 {
                status |= u8::from(
                    runtime::console_write(
                        console,
                        &output[..length],
                        runtime::CONSOLE_LINE_OUTPUT,
                    ) != length as u64,
                );
            }
            break;
        }
    }
    status |= u8::from(runtime::close_handle(handle) != 0);
    if status != 0 {
        let _ = runtime::console_write(console, FILE_ERROR, runtime::CONSOLE_LINE_ERROR);
    }
    status
}

fn handle_error(value: u64) -> bool {
    value >= runtime::ERROR_UNSUPPORTED_VERSION
}

fn change_directory(console: u64, path: &[u8]) -> u8 {
    let handle = runtime::open_file(path);
    if handle_error(handle) {
        let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
        return 1;
    }
    let changed = runtime::set_working_directory(handle) == 0;
    let closed = runtime::close_handle(handle) == 0;
    if changed && closed {
        print_working_directory(console)
    } else {
        let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
        1
    }
}

fn print_working_directory(console: u64) -> u8 {
    // SAFETY: the single shell thread owns this fixed buffer in its mapped ABI
    // data page; no other reference lives across this synchronous syscall.
    let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
    let count = runtime::working_directory(&mut buffer[..runtime::PATH_MAX]);
    if count == 0 || count > runtime::PATH_MAX as u64 {
        let _ = runtime::console_write(console, DIRECTORY_ERROR, runtime::CONSOLE_LINE_ERROR);
        1
    } else {
        u8::from(
            runtime::console_write(
                console,
                &buffer[..count as usize],
                runtime::CONSOLE_LINE_OUTPUT,
            ) != count,
        )
    }
}

fn append(output: &mut [u8; LINE_CAPACITY], len: &mut usize, bytes: &[u8]) {
    let remaining = &mut output[*len..];
    *len += remaining.len().min(bytes.len());
    for (target, byte) in remaining.iter_mut().zip(bytes) {
        *target = *byte;
    }
}

fn append_u64(output: &mut [u8; LINE_CAPACITY], len: &mut usize, mut value: u64) {
    let mut digits = [0u8; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    append(output, len, &digits[start..]);
}

#[cfg(feature = "validation-boot")]
fn matches(actual: &[u8], expected: &[u8]) -> bool {
    actual == expected
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    runtime::exit(250)
}

#[cfg(not(feature = "validation-boot"))]
struct PerfIo(u64);
#[cfg(not(feature = "validation-boot"))]
impl perf::Io for PerfIo {
    fn ping(&mut self) -> u64 {
        runtime::ping()
    }
    fn create(&mut self) -> Result<runtime::UserStreamPair, runtime::StreamError> {
        runtime::stream_create()
    }
    fn read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, runtime::StreamError> {
        runtime::stream_read(handle, output)
    }
    fn write(&mut self, handle: u64, input: &[u8]) -> Result<usize, runtime::StreamError> {
        runtime::stream_write(handle, input)
    }
    fn close(&mut self, handle: u64) -> Result<(), runtime::StreamError> {
        runtime::stream_close(handle)
    }
    fn mark(&mut self, message: &[u8]) {
        let _ = runtime::console_write(self.0, message, runtime::CONSOLE_LINE_STATUS);
    }
}

#[cfg(not(feature = "validation-boot"))]
struct PerfNetIo<'a> {
    console: u64,
    buffer: &'a mut [u8; runtime::FILE_READ_MAX],
}
#[cfg(not(feature = "validation-boot"))]
impl perf::NetIo for PerfNetIo<'_> {
    fn exchange(&mut self, tcp: bool, input: &[u8], output: &mut [u8]) -> u64 {
        let buffer = &mut self.buffer[..output.len()];
        let result = if tcp {
            runtime::tcp_exchange(0x0a00_0202, 18080, input, buffer)
        } else {
            runtime::udp_exchange(0x0a00_0202, 18081, input, buffer)
        };
        if result == output.len() as u64 {
            output.copy_from_slice(buffer);
        }
        result
    }
    fn mark(&mut self, message: &[u8]) {
        let _ = runtime::console_write(self.console, message, runtime::CONSOLE_LINE_STATUS);
    }
}
