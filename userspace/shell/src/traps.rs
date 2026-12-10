//! Share frequent trap wrappers within the shell's fixed RX budget. Keep this
//! outlining local: other applications have different code-size constraints.
use genos_user_runtime as runtime;

macro_rules! wrapper {
    ($name:ident($($argument:ident: $kind:ty),*)) => {
        #[inline(never)]
        pub fn $name($($argument: $kind),*) -> u64 {
            runtime::$name($($argument),*)
        }
    };
}

wrapper!(console_write(handle: u64, bytes: &[u8], kind: u64));
wrapper!(console_interrupt(console: u64, operation: u64));
wrapper!(read_handle(handle: u64, output: &mut [u8]));
wrapper!(write_handle(handle: u64, input: &[u8]));
wrapper!(open_file_with_rights(path: &[u8], rights: u64));
wrapper!(stat_handle(handle: u64, stat: &mut runtime::UserFileStat));
wrapper!(process_status(handle: u64, status: &mut runtime::UserProcessStatus));
wrapper!(network_config(config: &mut runtime::UserNetworkConfig));
#[cfg(feature = "validation-boot")]
wrapper!(socket_connect(handle: u64, target: u32, port: u16));
#[cfg(feature = "validation-boot")]
wrapper!(socket_receive(handle: u64, output: &mut [u8]));
#[cfg(feature = "validation-boot")]
wrapper!(socket_status(handle: u64, status: &mut runtime::UserSocketStatus));
#[cfg(feature = "validation-boot")]
wrapper!(socket_wait(handle: u64, readiness: u64, timeout_ticks: u64));

wrapper!(close_handle(handle: u64));
wrapper!(open_file(path: &[u8]));
wrapper!(sleep(ticks: u64));
wrapper!(read_directory(handle: u64, cursor: u64, entry: &mut runtime::UserDirectoryEntry));
wrapper!(create_directory(parent: u64, name: &[u8]));
wrapper!(process_launch(supervisor: u64, image: u64, mode: u64));
wrapper!(process_kill(handle: u64));
wrapper!(process_reap(handle: u64, status: &mut runtime::UserProcessStatus));
#[cfg(feature = "validation-boot")]
wrapper!(socket_open(protocol: u64));
#[cfg(feature = "validation-boot")]
wrapper!(socket_close(handle: u64));
#[cfg(feature = "validation-boot")]
wrapper!(socket_send(handle: u64, bytes: &[u8]));
#[cfg(feature = "validation-boot")]
wrapper!(socket_bind(handle: u64, port: u16));
#[cfg(feature = "validation-boot")]
wrapper!(socket_listen(handle: u64, backlog: u64));
#[cfg(feature = "validation-boot")]
wrapper!(socket_shutdown(handle: u64, direction: u64));
#[cfg(feature = "validation-boot")]
wrapper!(socket_accept(handle: u64));
