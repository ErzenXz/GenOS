#![no_std]

//! Pure boot-image validation shared by the UEFI loader and host tests.
pub mod firmware_exit;
pub mod kernel_elf;
pub mod pages;
