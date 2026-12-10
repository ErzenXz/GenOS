//! Isolated validation workload: only the harness's disposable disk is attached.
use kernel::{
    permanent_dma::PermanentDma,
    storage_device::SectorIo,
    virtio_block::{self, BlockDevice, PciTransport, QueueMemory},
    virtio_console::{self, Console, Dma},
};

static BLOCK: PermanentDma<QueueMemory> = PermanentDma::new(QueueMemory::new());
static CONSOLE: PermanentDma<Dma> = PermanentDma::new(Dma::new());
const POLLS: usize = 1_000_000;

pub fn run() {
    if !block() || !console() {
        crate::serial::println("HVM_PROFILE_FAILED");
    } else if !crate::network_device::hvm_lifecycle_probe() {
        crate::serial::println("HVM_NETWORK_REJECTED");
    } else {
        crate::serial::println("HVM_PROFILE_OK");
    }
    crate::arch::halt_loop()
}

fn block() -> bool {
    let Some(location) = crate::virtio_bus::find(virtio_block::PCI_DEVICE_ID) else {
        crate::serial::println("HVM_BLOCK_ABSENT");
        return false;
    };
    let Some(regions) = crate::virtio_bus::admit(location, virtio_block::PCI_DEVICE_ID, 8) else {
        crate::serial::println("HVM_BLOCK_PCI_REJECTED");
        return false;
    };
    let mut claim = BLOCK.try_claim().expect("one block probe");
    // SAFETY: the sole irreversible claim refers to permanently reserved kernel
    // storage, not movable stack/allocator RAM; no earlier device publication.
    // Admitted modern PCI spans retain supervisor writable identity mappings.
    let mut block = unsafe {
        let Some(transport) = PciTransport::new(
            regions.common.base,
            regions.device.unwrap().base,
            regions.notify.base,
            regions.notify.length,
            regions.notify_multiplier,
        ) else {
            return false;
        };
        BlockDevice::new(&mut *claim.as_mut_ptr(), transport)
    };
    if block.initialize(POLLS).is_err() {
        crate::serial::println("HVM_BLOCK_REJECTED");
        return false;
    }
    let bytes = [0xa7; 512];
    let mut output = [0; 512];
    if block.capacity_sectors() != 4096
        || block.write(3, &bytes).is_err()
        || block.flush().is_err()
        || block.read(3, &mut output).is_err()
        || output != bytes
        || block.read(4096, &mut output) != Err(virtio_block::Error::Range)
    {
        return false;
    }
    crate::serial::println(
        "HVM_BLOCK_IO_OK capacity=4096 read=true write=true flush=true range=denied",
    );
    if !block.stop(POLLS)
        || block.restart(POLLS).is_err()
        || block.read(3, &mut output).is_err()
        || output != bytes
    {
        return false;
    }
    crate::serial::println("HVM_BLOCK_RESTART_OK");
    if !block.remove(POLLS)
        || block.flush() != Err(virtio_block::Error::NotReady)
        || block.restart(POLLS) != Err(virtio_block::Error::NotReady)
    {
        return false;
    }
    crate::serial::println("HVM_BLOCK_REMOVE_OK");
    true
}

fn console() -> bool {
    let Some(location) = crate::virtio_bus::find(virtio_console::PCI_DEVICE_ID) else {
        return false;
    };
    let Some(regions) = crate::virtio_bus::admit(location, virtio_console::PCI_DEVICE_ID, 0) else {
        return false;
    };
    let mut claim = CONSOLE.try_claim().expect("one console probe");
    // SAFETY: as for BLOCK, this sole claim consumes permanently reserved DMA
    // storage before publication. Admitted regions retain mapping/provenance;
    // no IRQ handler accesses this polled console or its common selectors.
    let mut console = unsafe {
        Console::new(
            virtio_console::Regions {
                common: regions.common.base,
                notify: regions.notify.base,
                notify_length: regions.notify.length,
                notify_multiplier: regions.notify_multiplier,
            },
            &mut *claim.as_mut_ptr(),
        )
    };
    if console.initialize(POLLS).is_err() {
        return false;
    }
    for (request, reply) in [
        (
            b"genos-console-first\n".as_slice(),
            b"host-first\n".as_slice(),
        ),
        (
            b"genos-console-restart\n".as_slice(),
            b"host-restart\n".as_slice(),
        ),
    ] {
        if console.write(request).is_err() {
            return false;
        }
        let mut sent = false;
        for _ in 0..POLLS {
            match console.poll_transmit() {
                Ok(true) => {
                    sent = true;
                    break;
                }
                Ok(false) => {}
                Err(_) => return false,
            }
        }
        if !sent {
            return false;
        }
        crate::serial::println("HVM_CONSOLE_TX_OK");
        let mut bytes = [0; 32];
        let mut count = 0;
        for _ in 0..10_000_000 {
            match console.read(&mut bytes[count..]) {
                Ok(length) => {
                    count += length;
                    if count == reply.len() {
                        break;
                    }
                    if count > reply.len() {
                        return false;
                    }
                }
                Err(_) => return false,
            }
            core::hint::spin_loop();
        }
        if &bytes[..count] != reply {
            return false;
        }
        crate::serial::println("HVM_CONSOLE_RX_OK");
        if request == b"genos-console-first\n"
            && (console.stop(POLLS).is_err() || console.restart(POLLS).is_err())
        {
            return false;
        }
    }
    if console.remove(POLLS).is_err()
        || console.restart(POLLS) != Err(virtio_console::Error::NotReady)
    {
        return false;
    }
    crate::serial::println("HVM_CONSOLE_RESTART_REMOVE_OK");
    true
}
