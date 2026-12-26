#![no_std]

#[cfg(test)]
extern crate std;

pub mod boot_cpu;
pub mod boot_image;
pub mod capability;
pub mod console_interrupt;
pub mod console_mode;
pub mod console_text;
pub mod context_slot;
pub mod cpu_context;
pub mod cpu_entry;
pub mod cpu_local;
pub mod cpu_paging;
pub mod dhcp;
pub mod diagnostic_counter;
pub mod display;
pub mod dma_buffer;
pub mod elf;
pub mod endpoint;
pub mod entropy;
pub mod exception;
pub mod execution_state;
pub mod file_handle;
pub mod file_snapshot;
pub mod file_tool_command;
pub mod file_tools;
pub mod frame_grant;
pub mod geometry;
#[cfg(feature = "growth-provider")]
pub mod growth_provider;
pub mod input;
pub mod input_state;
#[cfg(any(test, feature = "validation-boot"))]
pub mod integer_state;
pub mod ipc;
pub mod ipv6;
pub mod jobs;
pub mod latency_budget;
#[cfg(any(test, feature = "performance-metrics"))]
pub mod masked_span;
pub mod memory_report;
pub mod native_image;
pub mod native_spawn;
pub mod net;
pub mod page_table;
pub mod path_policy;
pub mod permanent_dma;
pub mod physmem;
pub mod pipeline;
pub mod pipeline_redirect;
pub mod power;
pub mod process_handle;
pub mod protection;
pub mod ramfs;
pub mod recovery;
pub mod recovery_console;
pub mod request;
pub mod restart;
pub mod rx_queue;
pub mod sandbox;
pub mod scheduler;
pub mod scoped_cell;
pub mod segments;
pub mod serial_keys;
pub mod serial_prompt;
pub mod serial_transport;
pub mod session;
pub mod session_volume;
pub mod smp_topology;
pub mod socket;
pub mod stack;
pub mod storage_device;
pub mod storage_format;
pub mod stored_program;
pub mod stream;
pub mod supervision;
pub mod syscall;
pub mod tasks;
pub mod tcp_reassembly;
pub mod tcp_timing;
pub mod tick_clock;
pub mod tx_queue;
pub mod user_copy;
pub mod user_heap;
pub mod userspace_copy;
pub mod vfs;
pub mod vfs_snapshot;
pub mod virtio_block;
pub mod virtio_console;
pub mod virtio_pci;
pub mod virtio_profile;
pub mod xstate;

#[cfg(test)]
extern crate self as kernel;
#[cfg(test)]
mod irq_schedule_tests;
#[cfg(test)]
#[path = "network_transport_tests.rs"]
mod network_transport;
#[cfg(test)]
mod ownership_schedule_tests;
#[cfg(test)]
mod scoped_state_tests;
#[cfg(test)]
use network_transport::{network_device, serial};

#[cfg(test)]
mod arch {
    // Host transport/storage tests exercise state machines without CPU entry.
    pub fn with_execution_scope<R>(
        _: crate::execution_state::Scope,
        operation: impl FnOnce() -> R,
    ) -> R {
        operation()
    }
    pub fn timestamp_cycles() -> u64 {
        panic!("unexpected hardware clock access in host test")
    }
    pub fn disable_interrupts() {
        panic!("unexpected privileged IRQ control in host test")
    }
    pub fn halt_loop() -> ! {
        panic!("unexpected privileged halt in host test")
    }
    pub unsafe fn inb(_: u16) -> u8 {
        panic!("unexpected hardware I/O in driver test")
    }
    pub unsafe fn inw(_: u16) -> u16 {
        panic!("unexpected hardware I/O in driver test")
    }
    pub unsafe fn inl(_: u16) -> u32 {
        panic!("unexpected hardware I/O in driver test")
    }
    pub unsafe fn outb(_: u16, _: u8) {
        panic!("unexpected hardware I/O in driver test")
    }
    pub unsafe fn outw(_: u16, _: u16) {
        panic!("unexpected hardware I/O in driver test")
    }
    pub unsafe fn outl(_: u16, _: u32) {
        panic!("unexpected hardware I/O in driver test")
    }
}
#[cfg(test)]
#[allow(dead_code)] // Compile production TX/RX paths without privileged hardware I/O.
#[path = "network_device.rs"]
mod network_device_under_test;
#[cfg(test)]
#[allow(dead_code)] // Compile storage policy without issuing hardware commands.
#[path = "storage.rs"]
mod storage_under_test;
#[cfg(test)]
#[allow(dead_code)]
#[path = "virtio_bus.rs"]
mod virtio_bus;
