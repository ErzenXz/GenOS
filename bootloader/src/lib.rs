#![no_std]

//! Pure boot-image validation shared by the UEFI loader and host tests.

extern crate alloc;
pub mod envelope;
pub mod firmware_exit;
pub mod kernel_elf;
pub mod pages;

pub mod selection;
#[cfg(any(test, all(feature = "smp-park", target_os = "uefi")))]
pub mod smp;
