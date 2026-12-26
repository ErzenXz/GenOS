#![no_std]
#![no_main]

mod arch;
mod cpu;
mod input_hw;
mod interrupts;
mod memory;
mod network;
mod network_device;
mod paging;
#[cfg(feature = "performance-metrics")]
mod performance;
mod power_platform;
mod ramfs;
mod rtc;
mod runtime;
mod serial;
mod shell;
#[cfg(feature = "smp-park")]
mod smp;
mod storage;
mod userspace;
mod virtio_bus;
#[cfg(feature = "hvm-test")]
mod virtio_vm_probe;

use core::panic::PanicInfo;
use genos_abi::BootInfo;
use kernel::tasks::{TaskRegistry, TaskState};
use kernel::vfs::RamVfs;

#[no_mangle]
pub extern "sysv64" fn _start(boot_info: &'static BootInfo) -> ! {
    if !arch::claim_boot_cpu() {
        arch::halt_loop();
    }
    // SAFETY: the boot claim grants this CPU exclusive ownership of the kernel
    // stack. The immutable BootInfo outlives the non-returning transfer.
    unsafe { arch::enter_boot_stack(boot_info, kernel_main) }
}

// Keep the large runtime/VFS frame out of the firmware-stack admission shim.
#[inline(never)]
extern "sysv64" fn kernel_main(boot_info: &'static BootInfo) -> ! {
    serial::init();
    serial::println("GenOS kernel entered");
    serial::println(if cfg!(feature = "validation-boot") {
        "BOOT_MODE validation"
    } else {
        "BOOT_MODE normal"
    });

    unsafe extern "C" {
        static __kernel_text_start: u8;
        static __kernel_data_end: u8;
    }
    let kernel_start = core::ptr::addr_of!(__kernel_text_start) as u64;
    let kernel_end = core::ptr::addr_of!(__kernel_data_end) as u64;
    if kernel_end <= kernel_start
        || genos_abi::boot_memory::validate_boot_info(
            boot_info,
            core::ptr::from_ref(boot_info) as u64,
            kernel_start,
            kernel_end - kernel_start,
        )
        .is_err()
    {
        serial::println("BOOT_INFO_REJECTED");
        arch::halt_loop();
    }
    serial::println("BOOT_MEMORY_MAP_VALIDATED");

    arch::init();
    #[cfg(feature = "smp-park")]
    smp::run(boot_info);
    if !kernel::recovery::boundary_is_minimal() {
        serial::println("RECOVERY_BOUNDARY_FAILED");
        arch::halt_loop();
    }
    serial::println("RECOVERY_BOUNDARY_OK");
    memory::init(boot_info);
    if paging::init_protected_address_space().is_err() {
        serial::println("PAGING_FAILED");
        arch::halt_loop();
    }

    if !arch::init_page_protections() || paging::protect_kernel_image().is_err() {
        serial::println("CPU_PROTECTIONS_FAILED");
        arch::halt_loop();
    }
    if arch::install_stack_guards().is_err() {
        serial::println("KERNEL_STACK_GUARDS_FAILED");
        arch::halt_loop();
    }
    interrupts::init();
    if paging::protect_kernel_page(arch::idt_address(), false, false).is_err() {
        serial::println("IDT_PROTECTION_FAILED");
        arch::halt_loop();
    }
    serial::println("IDT_READONLY_READY");
    if paging::seal_kernel_mappings(boot_info).is_err() {
        serial::println("PHYSICAL_ALIAS_POLICY_FAILED");
        arch::halt_loop();
    }
    // The modern VirtIO network path uses MSI-X for normal RX/TX completion.
    // Enable interrupts before DHCP so the boot networking proof exercises the
    // same completion path as the runtime instead of silently polling.
    interrupts::enable();
    #[cfg(feature = "hvm-test")]
    virtio_vm_probe::run();
    let mut entropy_probe = zeroize::Zeroizing::new([0; 32]);
    serial::println(if kernel::entropy::fill(&mut *entropy_probe).is_ok() {
        "ENTROPY_READY source=cpu csprng=chacha20"
    } else {
        "ENTROPY_UNAVAILABLE secrets=unsupported"
    });
    #[cfg(not(feature = "memory-test-faults"))]
    network::init();
    // SAFETY: validate_boot_info admitted this nonempty retained extent, bounded
    // by isize::MAX and disjoint from the kernel/BootInfo. The firmware handoff
    // keeps its initialized bytes mapped and immutable for the complete boot;
    // the frame allocator excludes retained pages and no device owns this image.
    let initrd_bytes = if boot_info.initrd.size == 0 {
        &[]
    } else {
        unsafe {
            core::slice::from_raw_parts(
                boot_info.initrd.base as *const u8,
                boot_info.initrd.size as usize,
            )
        }
    };
    let initrd = ramfs::RamFs::from_initrd(initrd_bytes);
    if !userspace::register_program_storage(initrd.bytes()) {
        serial::println("PROGRAM_STORAGE_FAILED");
        arch::halt_loop();
    }
    let Some(init_program) = initrd.find("INIT.ELF") else {
        serial::println("USER_ELF_MISSING");
        arch::halt_loop();
    };
    let Some(shell_program) = initrd.find("SHELL.ELF") else {
        serial::println("USER_SHELL_MISSING");
        arch::halt_loop();
    };
    if !userspace::register_init_elf(init_program.data) {
        serial::println("USER_ELF_INVALID");
        arch::halt_loop();
    }
    if !userspace::register_shell_elf(shell_program.data) {
        serial::println("USER_SHELL_INVALID");
        arch::halt_loop();
    }
    #[cfg(feature = "memory-test-faults")]
    {
        let enabled = arch::interrupts_enabled();
        let restored = arch::without_interrupts(|| {
            let outer = !arch::interrupts_enabled();
            let inner = arch::without_interrupts(|| !arch::interrupts_enabled());
            outer && inner && !arch::interrupts_enabled()
        }) && arch::interrupts_enabled() == enabled;
        if !restored || !memory::run_hygiene_probe() {
            serial::println("MEMORY_HYGIENE_FAILED");
            arch::halt_loop();
        }
        serial::println("MEMORY_HYGIENE_READY bytes=4096 invalid_free=denied reused=zero");
        if !paging::run_ownership_probe() {
            serial::println("FRAME_OWNERSHIP_FAILED");
            arch::halt_loop();
        }
        serial::println("FRAME_OWNERSHIP_READY stale=denied foreign=denied alias=denied pinned=denied reclaimed=true");
        if !memory::run_buffer_use_probe() {
            serial::println("FRAME_BUFFER_USE_FAILED");
            arch::halt_loop();
        }
        serial::println("FRAME_BUFFER_USE_READY shared=denied pinned=denied stale=denied exhausted=denied reclaimed=true");
        if !paging::run_shared_mapping_probe() {
            serial::println("FRAME_USER_SHARING_FAILED");
            arch::halt_loop();
        }
        serial::println("FRAME_USER_SHARING_READY readonly=true authority=denied exhausted=denied quota=denied allocation_points=3 revoked=true cpu=remapped reclaimed=true");
        if !paging::run_pressure_probe()
            || !paging::run_user_copy_probe()
            || !paging::run_translation_probe()
            || !paging::run_heap_probe()
        {
            serial::println("MEMORY_AUTHORITY_FAILED");
            arch::halt_loop();
        }
        serial::println("MEMORY_PRESSURE_READY owner_limit=64 isolated=true reclaimed=true");
        serial::println("USER_COPY_READY bounded=true permissions=true atomic=true stale=denied");
        serial::println("TLB_RETIREMENT_READY switched=true reused=true reclaimed=true");
        serial::println("IRQ_CRITICAL_SECTION_READY nested=preserved outer=restored");
        serial::println("USER_HEAP_ROLLBACK_READY allocation_points=32 foreign=denied double=denied reused=zero reclaimed=true cpu=remapped roots=isolated denied=intact");
    }
    #[cfg(feature = "memory-test-faults")]
    if !userspace::run_memory_rollback_probe(init_program.data) {
        serial::println("MEMORY_ROLLBACK_FAILED");
        arch::halt_loop();
    }
    // Full-capacity allocator probes precede the real device's lifetime pin.
    // Normal boot retains its existing network initialization order.
    #[cfg(feature = "memory-test-faults")]
    network::init();
    if cfg!(feature = "validation-boot") {
        userspace::run_probe(init_program.data);
        #[cfg(feature = "validation-boot")]
        {
            if !userspace::state_owner_probe(init_program.data) {
                serial::println("PROCESS_OWNER_FAILED");
                arch::halt_loop();
            }
            serial::println("PROCESS_OWNER_READY full=denied rights=denied stale=denied pending=revoked generations=preserved reclaimed=true");
        }
        let dynamic_probe = match userspace::launch_init() {
            Ok(result) => result,
            Err(_) => {
                serial::println("USER_ELF_BOOT_LAUNCH_FAILED");
                arch::halt_loop();
            }
        };
        serial::print("USER_BOOT_INIT pid=");
        serial::print_u64(dynamic_probe.pid as u64);
        serial::println("");
    }
    let mut vfs = RamVfs::new();
    vfs.init_root();
    if !memory::report().is_ok_and(|report| vfs.write("/MEMORY.STATUS", report.as_bytes()).is_ok())
    {
        serial::println("MEMORY_STATUS_FAILED");
        arch::halt_loop();
    }
    #[cfg(feature = "performance-metrics")]
    if vfs
        .write("/PERF.STATUS", b"measured release snapshot\n")
        .is_err()
        || vfs
            .write("/SPAN.STATUS", b"masked interval snapshot\n")
            .is_err()
    {
        serial::println("PERFORMANCE_STATUS_FAILED");
        arch::halt_loop();
    }
    let _ = vfs.mkdir("/USER");
    for file in initrd.iter() {
        if !file.name.ends_with(".APP")
            && file.name != "INIT.ELF"
            && file.name != "SHELL.ELF"
            && file.name != "SDK.ELF"
        {
            vfs.seed_file(file.name, file.data);
        }
    }
    if !storage::init_session_ramfs(&mut vfs) {
        serial::println("RAMFS_TEMP_FAILED");
        arch::halt_loop();
    }
    serial::println("RAMFS_TEMPORARY_READY");
    let (_, persistent_fs) = storage::mount_or_create(&mut vfs);
    serial::println("VFS_READY");
    if cfg!(feature = "validation-boot") {
        userspace::run_lifecycle_probe(&mut vfs);
        // The lifecycle probe deliberately exercises a write through a temporary
        // manager. Do not let its fixture become part of the mounted user volume.
        let _ = vfs.remove("/USER/APP.TXT");
        userspace::run_supervisor_cleanup_probe();
        serial::println("SUPERVISOR_CLEANUP_READY");
        #[cfg(feature = "validation-boot")]
        userspace::run_stream_probe();
        #[cfg(feature = "validation-boot")]
        if !userspace::run_service_probe() {
            serial::println("USER_SERVICE_GROUPS_FAILED");
            arch::halt_loop();
        }
        #[cfg(feature = "memory-test-faults")]
        if !userspace::run_service_rollback_probe() {
            serial::println("USER_SERVICE_ROLLBACK_FAILED");
            arch::halt_loop();
        }
        #[cfg(feature = "validation-boot")]
        userspace::run_stored_program_probe();
        #[cfg(feature = "memory-test-faults")]
        userspace::run_native_spawn_probe();
        userspace::run_transactional_rollback_probe();
        serial::println("RUNTIME_ROLLBACK_READY");
        userspace::run_process_generation_stress_probe();
        serial::println("PROCESS_GENERATION_STRESS_READY");
        if let Some(application) = initrd.find("SDK.ELF") {
            if !userspace::run_sdk_probe(application.data) {
                serial::println("SDK_APPLICATION_FAILED");
                arch::halt_loop();
            }
        }

        let scheduler_benchmark = kernel::tasks::benchmark_scheduler_policy();
        if scheduler_benchmark.dispatches == 0
            || scheduler_benchmark.max_dispatch_latency_ticks == 0
        {
            serial::println("SCHED_DISPATCH_BENCH_FAILED");
            arch::halt_loop();
        }
        serial::print("SCHED_DISPATCH_BENCH dispatches=");
        serial::print_u64(scheduler_benchmark.dispatches);
        serial::print(" max_latency_ticks=");
        serial::print_u64(scheduler_benchmark.max_dispatch_latency_ticks);
        serial::print(" avg_latency_milliticks=");
        serial::print_u64(scheduler_benchmark.average_latency_milliticks());
        serial::println("");
        serial::println("SCHED_DISPATCH_BENCH_OK");
    }

    let mut tasks = TaskRegistry::new();
    let task_ids = runtime::TaskIds {
        desktop: tasks.register("desktop", TaskState::Running, 96),
        shell: tasks.register("shell", TaskState::Ready, 48),
        input: tasks.register("input", TaskState::Waiting, 24),
        vfs: tasks.register("vfs", TaskState::Ready, 40),
        idle: tasks.register("idle", TaskState::Sleeping, 8),
    };
    let _ = tasks.register("taskmgr", TaskState::Ready, 32);
    let mut processes = userspace::ProcessManager::new();
    let shell_task = runtime::SHELL_TASK_ID;
    processes.spawn_shell(shell_task).unwrap_or_else(|_| {
        serial::println("USER_SHELL_LAUNCH_FAILED");
        arch::halt_loop();
    });
    let mut runtime =
        runtime::RuntimeCoordinator::new(tasks, task_ids, processes, vfs, persistent_fs);
    if cfg!(feature = "validation-boot") {
        if !runtime.run_headless_boot_probe(4096) {
            serial::println("HEADLESS_RUNTIME_FAILED");
            arch::halt_loop();
        }
        if !runtime.run_console_transcript_probe() {
            serial::println("CONSOLE_TRANSCRIPT_FAILED");
            arch::halt_loop();
        }
        if !runtime.process_snapshot_is_authoritative() {
            serial::println("PROCESS_SNAPSHOT_FAILED");
            arch::halt_loop();
        }
        if !runtime.unified_handle_table_is_authoritative() {
            serial::println("UNIFIED_HANDLE_TABLE_FAILED");
            arch::halt_loop();
        }
        if !runtime.async_request_identity_is_authoritative() {
            serial::println("ASYNC_REQUEST_IDENTITY_FAILED");
            arch::halt_loop();
        }
        #[cfg(feature = "validation-boot")]
        if !runtime.run_service_console_probe() {
            serial::println("USER_SERVICE_CONSOLE_FAILED");
            arch::halt_loop();
        }
    }
    serial::println("TASKS_READY");
    serial::println("SCHED_READY");
    serial::println("RUNTIME_COORDINATOR_READY");
    if cfg!(feature = "validation-boot") {
        serial::println("HEADLESS_RUNTIME_READY");
        serial::println("PROCESS_SNAPSHOT_READY");
        serial::println("UNIFIED_HANDLE_TABLE_READY");
        serial::println("ASYNC_REQUEST_IDENTITY_READY");
        serial::println("CONSOLE_TRANSCRIPT_READY");
        if !arch::report_stack_usage() {
            serial::println("KERNEL_STACK_BUDGET_FAILED");
            arch::halt_loop();
        }
    }

    serial::println("SERVER_TERMINAL_READY mode=serial ui=off");
    serial::println("SERIAL_TERMINAL_READY port=com1");
    serial::println("GENOS_READY");

    shell::run_terminal(boot_info, runtime);
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    serial::println("KERNEL PANIC");
    if let Some(location) = info.location() {
        serial::print("at ");
        serial::print(location.file());
        serial::print(":");
        serial::print_u64(location.line() as u64);
        serial::println("");
    }
    arch::halt_loop();
}
