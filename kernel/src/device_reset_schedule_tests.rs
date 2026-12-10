//! Seeded reset schedules use the real driver and permanent DMA claim. The
//! CommonConfig seam controls device status only; no hardware DMA runs here.
use super::*;

struct ResetSchedule {
    reads: usize,
    writes: usize,
    complete_after: usize,
}

impl CommonConfig for ResetSchedule {
    fn status(&mut self) -> u8 {
        self.reads += 1;
        if self.reads > self.complete_after {
            0
        } else {
            4
        }
    }
    fn set_status(&mut self, value: u8) {
        assert_eq!(value, 0);
        self.writes += 1;
    }
    fn device_features(&mut self) -> u64 {
        panic!("reset cannot negotiate features")
    }
    fn driver_features(&mut self) -> u64 {
        panic!("reset cannot read features")
    }
    fn set_driver_features(&mut self, _: u64) {
        panic!("reset cannot publish features")
    }
}

#[test]
fn seeded_device_failure_reset_timeout_and_failed_recovery_preserve_dma() {
    for seed in [0xf604_1001_u32, 0xf604_1002, 0xf604_ffff, u32::MAX] {
        let polls = 1 + (seed as usize & 15);
        // Each seed exercises both completion at the last allowed poll and a
        // reset that would complete one poll too late. Both are terminal; a
        // later status change cannot authorize another reset or DMA claim.
        for timeout in [false, true] {
            let delay = polls - usize::from(!timeout);
            std::eprintln!(
                "F6.4 device seed={seed:#x} polls={polls} delay={delay} timeout={timeout}"
            );
            let storage = std::boxed::Box::leak(std::boxed::Box::new(PermanentDma::new(
                VirtioDmaMemory::new(),
            )));
            let mut common = [0u64; 7];
            let mut config = ResetSchedule {
                reads: 0,
                writes: 0,
                complete_after: delay,
            };
            {
                let mut device = VirtioNet::new(storage.try_claim().unwrap());
                device.ready = true;
                device.common = common.as_mut_ptr() as u64;
                let mut packet = PacketBuffer::empty();
                packet.bytes.fill(0x71);
                packet.len = 11;
                packet.owner = PacketOwner::Stack;
                // SAFETY: this test exclusively owns the permanent DMA claim
                // and live aligned RAM common-config stand-in. No real device
                // or IRQ accesses either region; only initialized fields are read.
                unsafe {
                    let memory = device.dma.as_mut_ptr();
                    (*memory).tx_buffer.0.fill(seed as u8);
                    (*memory).rx_buffers.0[7].fill((seed >> 8) as u8);
                    (*memory).rx_queue.available.index = seed as u16;
                    (*memory).tx_queue.available.index = (seed >> 16) as u16;
                    assert!(!device.fail());
                    assert_eq!(
                        mmio_read_u8(device.common, COMMON_DEVICE_STATUS),
                        VIRTIO_STATUS_FAILED
                    );
                    assert_eq!(device.stop_with(&mut config, polls), !timeout);
                    assert_eq!(config.reads, polls);
                    assert_eq!(config.writes, 1);
                    // Recovery fails again, followed by a late reset-complete
                    // observation. Neither event permits another reset attempt.
                    config.complete_after = 0;
                    for _ in 0..(2 + (seed as usize & 7)) {
                        assert!(!device.fail());
                        assert_eq!(device.stop_with(&mut config, polls + 1), !timeout);
                        assert!(!device.ready);
                        assert!(!device.transmit(&[0x77; 60]));
                        assert!(!device.receive(&mut packet));
                        assert_eq!((*memory).tx_buffer.0, [seed as u8; VIRTIO_BUFFER_BYTES]);
                        assert_eq!(
                            (*memory).rx_buffers.0[7],
                            [(seed >> 8) as u8; VIRTIO_BUFFER_BYTES]
                        );
                        assert_eq!((*memory).rx_queue.available.index, seed as u16);
                        assert_eq!((*memory).tx_queue.available.index, (seed >> 16) as u16);
                        assert!(storage.try_claim().is_err());
                    }
                }
                assert_eq!(
                    config.reads, polls,
                    "seed={seed:#x}: polling budget changed"
                );
                assert_eq!(config.writes, 1);
                assert_eq!(packet.bytes, [0x71; MAX_FRAME]);
                assert_eq!(packet.len, 11);
                assert!(packet.owner == PacketOwner::Stack);
            }
            // An exposed claim intentionally cannot be reclaimed even after
            // reset completion or owner drop; this is quarantine, not a leak
            // hidden by claiming that DMA is reusable.
            assert!(storage.try_claim().is_err(), "seed={seed:#x}");
        }
    }
}
