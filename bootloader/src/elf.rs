use bootloader::kernel_elf::Image;
use bootloader::pages::{Pages, UefiAllocator};
use uefi::prelude::Status;

pub struct LoadedKernel {
    pub entry: u64,
    pages: Pages<UefiAllocator>,
}

impl LoadedKernel {
    pub fn retain(self) {
        self.pages.retain();
    }
}

pub fn load_kernel(bytes: &[u8]) -> Result<LoadedKernel, Status> {
    // No allocation or destination write occurs until every segment, entry,
    // source range and permission request has passed the bounded contract.
    let image = Image::parse(bytes).map_err(rejected)?;
    image
        .validate_source_address(bytes.as_ptr() as u64)
        .map_err(rejected)?;
    let destination = Pages::allocate(
        UefiAllocator,
        Some(image.image_start()),
        image.pages(),
        true,
    )?;
    if destination.address() != image.image_start() {
        return Err(Status::LOAD_ERROR);
    }
    // SAFETY: successful exact-address UEFI allocation owns this whole bounded
    // page span and refuses overlap with live loader/firmware allocations.
    // Source collision was checked above; the immutable plan validates every
    // copy interval. Raw writes initialize all pages before any reference to
    // their contents exists. Ownership is retained for the kernel handoff.
    // The loader is single-threaded, before ExitBootServices and kernel IRQs.
    unsafe {
        core::ptr::write_bytes(destination.as_ptr(), 0, image.image_size());
        for (offset, file) in image.copies() {
            core::ptr::copy_nonoverlapping(
                file.as_ptr(),
                destination.as_ptr().add(offset),
                file.len(),
            );
        }
    }
    Ok(LoadedKernel {
        entry: image.entry(),
        pages: destination,
    })
}

fn rejected(error: bootloader::kernel_elf::Error) -> Status {
    uefi::println!("KERNEL_ELF_REJECTED reason={:?}", error);
    Status::LOAD_ERROR
}
