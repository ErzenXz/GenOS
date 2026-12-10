//! BSP-owned PCI configuration mechanism 1; no IRQ handler accesses selectors.
use kernel::virtio_pci::{self, ConfigAccess, Regions};

#[derive(Clone, Copy)]
pub struct Location {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

pub struct Config(pub Location);
impl ConfigAccess for Config {
    fn read(&mut self, offset: u8) -> u32 {
        let address = selector(self.0, offset);
        // SAFETY: admitted BSP owns the PCI selector; interrupt handlers never
        // access CF8/CFC. Reads are aligned inside the 256-byte function space.
        unsafe {
            crate::arch::outl(0xcf8, address);
            crate::arch::inl(0xcfc)
        }
    }
    fn write(&mut self, offset: u8, value: u32) {
        // SAFETY: same exclusive selector ownership. Only the pre-publication
        // sizing transaction writes BARs, restoring them before decoding resumes.
        unsafe {
            crate::arch::outl(0xcf8, selector(self.0, offset));
            crate::arch::outl(0xcfc, value);
        }
    }
    fn write_command(&mut self, value: u16) {
        // SAFETY: aligned 16-bit command access avoids replaying W1C status;
        // same BSP config ownership. No DMA is published during sizing.
        unsafe {
            crate::arch::outl(0xcf8, selector(self.0, 4));
            crate::arch::outw(0xcfc, value);
        }
    }
}

fn selector(location: Location, offset: u8) -> u32 {
    0x8000_0000
        | u32::from(location.bus) << 16
        | u32::from(location.device) << 11
        | u32::from(location.function) << 8
        | u32::from(offset & !3)
}

#[cfg(feature = "hvm-test")]
pub fn find(id: u16) -> Option<Location> {
    for bus in 0..=255 {
        for device in 0..32 {
            for function in 0..8 {
                let location = Location {
                    bus,
                    device,
                    function,
                };
                if Config(location).read(0) == (u32::from(id) << 16 | 0x1af4) {
                    return Some(location);
                }
            }
        }
    }
    None
}

pub fn admit(location: Location, id: u16, device_bytes: u32) -> Option<Regions> {
    let mut config = Config(location);
    let mut bytes = [0; 256];
    for (index, chunk) in bytes.chunks_exact_mut(4).enumerate() {
        chunk.copy_from_slice(&config.read((index * 4) as u8).to_le_bytes());
    }
    let Some(bars) = virtio_pci::probe_bars(&mut config) else {
        crate::serial::print("VIRTIO_PCI_BAR_REJECTED command=0x");
        crate::serial::print_hex(u64::from(config.read(4)));
        crate::serial::println("");
        return None;
    };
    let Some(regions) = virtio_pci::admit(&bytes, &bars, id, device_bytes, mapped) else {
        crate::serial::println("VIRTIO_PCI_CAP_REJECTED");
        return None;
    };
    // Admission precedes the first memory decode/bus-master enable.
    let command = config.read(4) as u16;
    config.write_command(command | 6 | (1 << 10));
    if config.read(4) as u16 & 6 != 6 {
        return None;
    }
    Some(regions)
}

fn mapped(base: u64, length: u32) -> bool {
    #[cfg(not(test))]
    {
        crate::paging::admits_device_region(base, length)
    }
    #[cfg(test)]
    {
        let _ = (base, length);
        false
    }
}
