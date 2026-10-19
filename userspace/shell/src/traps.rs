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
