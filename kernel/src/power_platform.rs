use kernel::power::{Failure, Ports};

struct PlatformPorts;

impl PlatformPorts {
    fn pci(&mut self, address: u32) -> u32 {
        // SAFETY: the serialized BSP power coordinator is the sole caller after
        // all runtime dispatch and device discovery have stopped. These fixed
        // PCI configuration addresses select only the reference chipset; IRQ
        // handlers do not use CF8/CFC. Unknown IDs fail before any power write.
        unsafe {
            crate::arch::outl(0xcf8, address);
            crate::arch::inl(0xcfc)
        }
    }
}

impl Ports for PlatformPorts {
    fn host_id(&mut self) -> u32 {
        self.pci(0x8000_0000)
    }
    fn lpc_config(&mut self, register: u8) -> u32 {
        self.pci(0x8000_f800 | u32::from(register))
    }
    fn write_word(&mut self, port: u16, value: u16) {
        // SAFETY: power::request validated the reference chipset, ACPI enable
        // and mapped PMBASE. Dispatch, services and device activity are stopped;
        // this single BSP write requests S5 only after a successful storage drain.
        unsafe { crate::arch::outw(port, value) }
    }
    fn write_byte(&mut self, port: u16, value: u8) {
        // SAFETY: power::request validated ICH9; this sole BSP call writes its
        // fixed reset register after cleanup/drain. No request is retried.
        unsafe { crate::arch::outb(port, value) }
    }
    fn pause(&mut self) {
        // Give a virtual platform time to deliver its stop/reset event. The
        // fixed outer budget bounds an unresponsive device without a timer IRQ.
        for _ in 0..256 {
            core::hint::spin_loop();
        }
    }
}

pub fn request(reboot: bool) -> Failure {
    kernel::power::request(&mut PlatformPorts, reboot)
}
