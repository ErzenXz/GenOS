#![no_main]
#![no_std]

extern crate alloc;

mod elf;
mod firmware;
mod slots;

use alloc::vec::Vec;
use bootloader::pages::{Pages, UefiAllocator};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::{mem::size_of, panic::PanicInfo, time::Duration};
use genos_abi::{boot_memory, BootInfo, BOOTLOADER_VERSION};
use uefi::boot;
use uefi::fs::FileSystem;
use uefi::runtime::ResetType;
use uefi::{prelude::*, CStr16};

const CMDLINE: &str = "root=initrd console=serial ui=off";

type KernelEntry = extern "sysv64" fn(&'static BootInfo) -> !;

#[entry]
fn main() -> Status {
    if let Err(status) = boot_main() {
        if status == Status::OUT_OF_RESOURCES {
            if bootloader::pages::live_allocations() == 0 {
                halt_after_exit(b"BOOT_ALLOCATION_REJECTED reclaimed=true\r\n");
            }
            halt_after_exit(b"BOOT_ALLOCATION_REJECTED reclaimed=false\r\n");
        }
        uefi::println!("GenOS boot failed: {:?}", status);
        boot::stall(Duration::from_secs(5));
        uefi::runtime::reset(ResetType::SHUTDOWN, Status::ABORTED, None);
    }
    Status::SUCCESS
}

fn boot_main() -> Result<(), Status> {
    uefi::helpers::init().map_err(|e| e.status())?;
    uefi::println!("GenOS UEFI loader v{}", BOOTLOADER_VERSION);

    let mut volume = boot::get_image_file_system(boot::image_handle()).map_err(|e| e.status())?;
    let selected = slots::load(&mut volume)?;
    let mut fs = FileSystem::new(volume);
    let (kernel, initrd) = match selected {
        Some(payload) => payload,
        None => legacy_payload(&mut fs)?,
    };

    uefi::println!("Loading kernel ELF");
    let loaded_kernel = elf::load_kernel(&kernel)?;
    uefi::println!("Loading initrd");
    let (initrd_info, initrd_pages) = load_initrd(&initrd)?;

    let boot_info_pages = allocate_boot_info()?;
    let boot_info_ptr = boot_info_pages.as_ptr().cast::<BootInfo>();
    let mut boot_info = BootInfo::empty();
    boot_info.bootloader_version = BOOTLOADER_VERSION;
    boot_info.initrd = initrd_info;
    boot_info.set_cmdline(CMDLINE);
    #[cfg(feature = "smp-park")]
    let smp = bootloader::smp::prepare(&mut boot_info)?;

    // Release file/protocol owners before ExitBootServices. Loaded segments,
    // initrd and BootInfo have separate retained page allocations.
    drop(fs);
    drop(kernel);
    drop(initrd);
    // No owner that frees firmware memory may survive the first exit attempt.
    // All subsequent failures halt without unwinding or calling boot services.
    let kernel_entry = loaded_kernel.entry;
    loaded_kernel.retain();
    if let Some(pages) = initrd_pages {
        pages.retain();
    }
    boot_info_pages.retain();
    #[cfg(feature = "smp-park")]
    smp.retain();
    let memory_map = match firmware::exit() {
        Ok(map) => map,
        Err(_) => halt_after_exit(b"BOOT_FIRMWARE_EXIT_REJECTED\r\n"),
    };
    if fill_memory_map(&mut boot_info, &memory_map).is_err() {
        halt_after_exit(b"BOOT_MEMORY_MAP_REJECTED\r\n");
    }

    // SAFETY: boot_info_ptr is a retained, aligned page allocation; the loaded
    // ELF supplies the trusted SysV64 kernel entry. Neither operation returns
    // to boot services, and the handoff object remains live indefinitely.
    unsafe {
        addr_of_mut!(*boot_info_ptr).write(boot_info);
        let entry: KernelEntry = core::mem::transmute(kernel_entry);
        entry(&*boot_info_ptr);
    }
}

fn read_first(fs: &mut FileSystem, paths: &[&CStr16]) -> Option<Vec<u8>> {
    for path in paths {
        match fs.read(*path) {
            Ok(bytes) => {
                uefi::println!("Loaded {}", path);
                return Some(bytes);
            }
            Err(error) => {
                uefi::println!("Could not read {}: {:?}", path, error);
            }
        }
    }
    None
}

fn load_initrd(
    bytes: &[u8],
) -> Result<(genos_abi::InitrdInfo, Option<Pages<UefiAllocator>>), Status> {
    if bytes.is_empty() {
        return Ok((genos_abi::InitrdInfo { base: 0, size: 0 }, None));
    }

    let pages = bytes.len().div_ceil(4096);
    let allocation = Pages::allocate(UefiAllocator, None, pages, false)?;
    // SAFETY: the new retained allocation is exclusively owned and spans the
    // rounded byte length. Source is a separate live pool allocation; no kernel
    // reference is published until the complete copy and final map admission.
    unsafe {
        copy_nonoverlapping(bytes.as_ptr(), allocation.as_ptr(), bytes.len());
    }
    Ok((
        genos_abi::InitrdInfo {
            base: allocation.address(),
            size: bytes.len() as u64,
        },
        Some(allocation),
    ))
}

fn allocate_boot_info() -> Result<Pages<UefiAllocator>, Status> {
    let pages = size_of::<BootInfo>().div_ceil(4096);
    Pages::allocate(UefiAllocator, None, pages, false)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    halt_after_exit(b"BOOTLOADER_PANIC\r\n")
}

fn fill_memory_map(
    boot_info: &mut BootInfo,
    map: &firmware::FinalMap,
) -> Result<(), boot_memory::BootMemoryError> {
    let meta = map.meta;
    let bytes = map.bytes;
    boot_info.memory_map = boot_memory::decode_uefi_map(bytes, meta.desc_size, meta.desc_version)?;
    Ok(())
}

/// Fatal handoff errors cannot call boot services (including stall/printing).
fn halt_after_exit(message: &[u8]) -> ! {
    // SAFETY: the loader owns the boot CPU. Disabling interrupts and halting
    // contains failure without returning to firmware or unwinding page owners.
    unsafe {
        core::arch::asm!("cli", options(nomem, nostack));
    }
    serial_record(message);
    loop {
        // SAFETY: interrupts are disabled above; deliberately no continuation.
        unsafe {
            core::arch::asm!("hlt", options(nomem, nostack));
        }
    }
}

fn serial_record(message: &[u8]) {
    // SAFETY: bounded COM1 port access has no memory aliases or firmware calls.
    // Only the declared AL/DX registers are clobbered on this sole boot CPU.
    unsafe {
        for (port, byte) in [
            (0x3f9u16, 0u8),
            (0x3fb, 0x80),
            (0x3f8, 3),
            (0x3f9, 0),
            (0x3fb, 3),
            (0x3fa, 0xc7),
            (0x3fc, 0x0b),
        ] {
            core::arch::asm!("out dx, al", in("dx") port, in("al") byte, options(nomem, nostack));
        }
        for &byte in message {
            for _ in 0..100_000 {
                let status: u8;
                core::arch::asm!("in al, dx", in("dx") 0x3fdu16, out("al") status, options(nomem, nostack));
                if status & 0x20 != 0 {
                    core::arch::asm!("out dx, al", in("dx") 0x3f8u16, in("al") byte, options(nomem, nostack));
                    break;
                }
            }
        }
    }
}

fn legacy_payload(fs: &mut FileSystem) -> Result<(Vec<u8>, Vec<u8>), Status> {
    let kernel = read_first(
        fs,
        &[
            uefi::cstr16!("\\EFI\\GENOS\\KERNEL.ELF"),
            uefi::cstr16!("EFI\\GENOS\\KERNEL.ELF"),
            uefi::cstr16!("\\EFI\\BOOT\\KERNEL.ELF"),
            uefi::cstr16!("EFI\\BOOT\\KERNEL.ELF"),
        ],
    )
    .ok_or(Status::NOT_FOUND)?;
    let initrd = read_first(
        fs,
        &[
            uefi::cstr16!("\\EFI\\GENOS\\INITRD.GRD"),
            uefi::cstr16!("EFI\\GENOS\\INITRD.GRD"),
            uefi::cstr16!("\\EFI\\BOOT\\INITRD.GRD"),
            uefi::cstr16!("EFI\\BOOT\\INITRD.GRD"),
        ],
    )
    .unwrap_or_default();

    Ok((kernel, initrd))
}
