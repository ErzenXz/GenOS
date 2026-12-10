//! `genos-virtio-net-pci-v1`: VirtIO 1.2 CS01 (2022-07-01), modern PCI only.
//! Startup reset/feature admission; this grants no live DMA reclamation authority.

pub const NET_PCI_DEVICE_ID: u16 = 0x1041;
pub const VIRTIO_NET_F_MAC: u64 = 1 << 5;
pub const VIRTIO_F_VERSION_1: u64 = 1 << 32;
pub const NET_FEATURES: u64 = VIRTIO_NET_F_MAC | VIRTIO_F_VERSION_1;
pub const ACKNOWLEDGE: u8 = 1;
pub const DRIVER: u8 = 2;
pub const DRIVER_OK: u8 = 4;
pub const FEATURES_OK: u8 = 8;
pub const FAILED: u8 = 128;
pub const NEGOTIATED_STATUS: u8 = ACKNOWLEDGE | DRIVER | FEATURES_OK;

/// The caller owns an admitted common configuration region exclusively.
/// Feature methods select and access both 32-bit banks, least significant first.
pub trait CommonConfig {
    fn status(&mut self) -> u8;
    fn set_status(&mut self, value: u8);
    fn device_features(&mut self) -> u64;
    fn driver_features(&mut self) -> u64;
    fn set_driver_features(&mut self, value: u64);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InitError {
    AlreadyAttempted,
    ResetTimeout,
    MissingFeatures,
    UnexpectedFeatures,
    FeaturesRejected,
}

/// One startup attempt per DMA owner. A later zero status cannot turn an
/// unknown reset outcome into permission to reconstruct exposed queues.
#[derive(Default)]
pub struct Startup {
    attempted: bool,
    reset_failed: bool,
}

impl Startup {
    pub const fn new() -> Self {
        Self {
            attempted: false,
            reset_failed: false,
        }
    }

    /// Unknown startup quiescence is terminal for this permanent DMA owner,
    /// including through the driver's later stop/restart interface.
    pub fn reset_failed(&self) -> bool {
        self.reset_failed
    }

    /// Complete reset before negotiating, and return before queue publication.
    /// Failure retains the attempt and all DMA allocations. Repeated calls do
    /// no configuration I/O, including after a late reset completion.
    pub fn negotiate(
        &mut self,
        config: &mut impl CommonConfig,
        reset_polls: usize,
    ) -> Result<(), InitError> {
        self.negotiate_features(config, reset_polls, NET_FEATURES)
    }

    /// Negotiate the exact required subset of one pinned modern profile.
    /// The caller selects a reviewed mask including VERSION_1.
    pub fn negotiate_features(
        &mut self,
        config: &mut impl CommonConfig,
        reset_polls: usize,
        features: u64,
    ) -> Result<(), InitError> {
        if self.attempted {
            return Err(InitError::AlreadyAttempted);
        }
        self.attempted = true;
        let result = negotiate_inner(config, reset_polls, features);
        self.reset_failed = result == Err(InitError::ResetTimeout);
        if result.is_err() {
            let status = config.status();
            config.set_status(status | FAILED);
        }
        result
    }
}

fn negotiate_inner(
    config: &mut impl CommonConfig,
    reset_polls: usize,
    features: u64,
) -> Result<(), InitError> {
    config.set_status(0);
    let mut reset = false;
    for _ in 0..reset_polls {
        if config.status() == 0 {
            reset = true;
            break;
        }
        core::hint::spin_loop();
    }
    if !reset {
        return Err(InitError::ResetTimeout);
    }
    config.set_status(ACKNOWLEDGE);
    config.set_status(ACKNOWLEDGE | DRIVER);
    if features & VIRTIO_F_VERSION_1 == 0 || config.device_features() & features != features {
        return Err(InitError::MissingFeatures);
    }
    config.set_driver_features(features);
    if config.driver_features() != features {
        return Err(InitError::UnexpectedFeatures);
    }
    config.set_status(NEGOTIATED_STATUS);
    if config.status() != NEGOTIATED_STATUS {
        return Err(InitError::FeaturesRejected);
    }
    Ok(())
}

/// Each notification is a 16-bit write within the advertised PCI capability.
pub fn notification_address(base: u64, length: u32, multiplier: u32, offset: u16) -> Option<u64> {
    if multiplier != 0 && (multiplier < 2 || !multiplier.is_power_of_two()) {
        return None;
    }
    let relative = u64::from(multiplier) * u64::from(offset);
    if relative.checked_add(2)? > u64::from(length) {
        return None;
    }
    let address = base.checked_add(relative)?;
    address.checked_add(1)?;
    (address != 0 && address.is_multiple_of(2)).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    struct Device {
        status: u8,
        reset_delay: usize,
        reads: usize,
        offered: u64,
        selected: u64,
        corrupt: u64,
        rejected_status: Option<u8>,
        writes: Vec<u8>,
        feature_writes: usize,
    }

    impl Device {
        fn new() -> Self {
            Self {
                status: 0,
                reset_delay: 0,
                reads: 0,
                offered: u64::MAX,
                selected: 0,
                corrupt: 0,
                rejected_status: None,
                writes: Vec::new(),
                feature_writes: 0,
            }
        }
    }

    impl CommonConfig for Device {
        fn status(&mut self) -> u8 {
            self.reads += 1;
            if self.writes == [0] && self.reads <= self.reset_delay {
                DRIVER_OK
            } else {
                self.status
            }
        }
        fn set_status(&mut self, value: u8) {
            self.writes.push(value);
            self.status = if value == NEGOTIATED_STATUS {
                self.rejected_status.unwrap_or(value)
            } else {
                value
            };
        }
        fn device_features(&mut self) -> u64 {
            assert_eq!(self.status, ACKNOWLEDGE | DRIVER);
            self.offered
        }
        fn driver_features(&mut self) -> u64 {
            self.selected ^ self.corrupt
        }
        fn set_driver_features(&mut self, value: u64) {
            self.selected = value;
            self.feature_writes += 1;
        }
    }

    #[test]
    fn startup_reset_and_exact_features_precede_queues() {
        for offered in [NET_FEATURES, u64::MAX] {
            for delay in [0, 1, 3] {
                let mut device = Device::new();
                device.offered = offered;
                device.reset_delay = delay;
                assert_eq!(Startup::new().negotiate(&mut device, 4), Ok(()));
                assert_eq!(device.selected, NET_FEATURES);
                assert_eq!(device.writes, [0, 1, 3, 11]);
                assert_eq!(device.reads, delay + 2);
                assert_eq!(device.status & DRIVER_OK, 0);
            }
        }
    }

    #[test]
    fn each_modern_profile_selects_only_its_required_mask() {
        for features in [
            NET_FEATURES,
            crate::virtio_block::FEATURES,
            crate::virtio_console::FEATURES,
        ] {
            let mut device = Device::new();
            assert_eq!(
                Startup::new().negotiate_features(&mut device, 1, features),
                Ok(())
            );
            assert_eq!(device.selected, features);
            for bit in 0..64 {
                if features & (1 << bit) != 0 {
                    let mut missing = Device::new();
                    missing.offered &= !(1 << bit);
                    assert_eq!(
                        Startup::new().negotiate_features(&mut missing, 1, features),
                        Err(InitError::MissingFeatures)
                    );
                    assert_eq!(missing.feature_writes, 0);
                }
            }
        }
        for features in [0, VIRTIO_NET_F_MAC] {
            let mut device = Device::new();
            assert_eq!(
                Startup::new().negotiate_features(&mut device, 1, features),
                Err(InitError::MissingFeatures)
            );
            assert_eq!(device.feature_writes, 0);
        }
    }

    #[test]
    fn reset_budget_exhaustion_never_negotiates() {
        for budget in [0, 1, 4] {
            let mut device = Device::new();
            device.reset_delay = usize::MAX;
            assert_eq!(
                Startup::new().negotiate(&mut device, budget),
                Err(InitError::ResetTimeout)
            );
            assert_eq!(device.reads, budget + 1); // Includes FAILED read/modify/write.
            assert_eq!(device.feature_writes, 0);
            assert_eq!(device.writes.len(), 2);
            assert_ne!(device.status & FAILED, 0);
        }
    }

    #[test]
    fn repeated_reset_never_retries_after_success_failure_or_late_zero() {
        for budget in [0, 1, 4] {
            for delay in [0, usize::MAX] {
                let mut device = Device::new();
                device.reset_delay = delay;
                let mut startup = Startup::new();
                let result = startup.negotiate(&mut device, budget);
                assert_eq!(result.is_ok(), budget != 0 && delay == 0);
                assert_eq!(
                    startup.reset_failed(),
                    result == Err(InitError::ResetTimeout)
                );
                // Even a late observed reset does not re-arm this DMA owner.
                device.status = 0;
                device.reset_delay = 0;
                let reads = device.reads;
                let writes = device.writes.clone();
                let feature_writes = device.feature_writes;
                for _ in 0..32 {
                    assert_eq!(
                        startup.negotiate(&mut device, 4),
                        Err(InitError::AlreadyAttempted)
                    );
                }
                assert_eq!(device.reads, reads);
                assert_eq!(device.writes, writes);
                assert_eq!(device.feature_writes, feature_writes);
                assert_eq!(
                    startup.reset_failed(),
                    result == Err(InitError::ResetTimeout)
                );
            }
        }
    }

    #[test]
    fn missing_required_features_fail_before_selection() {
        for offered in [0, 1 << 5, 1 << 32] {
            let mut device = Device::new();
            device.offered = offered;
            assert_eq!(
                Startup::new().negotiate(&mut device, 1),
                Err(InitError::MissingFeatures)
            );
            assert_eq!(device.feature_writes, 0);
            assert_eq!(device.writes, [0, 1, 3, 3 | FAILED]);
        }
    }

    #[test]
    fn every_unexpected_selected_bit_and_missing_bit_is_rejected() {
        for bit in 0..64 {
            let mut device = Device::new();
            device.corrupt = 1 << bit;
            assert_eq!(
                Startup::new().negotiate(&mut device, 1),
                Err(InitError::UnexpectedFeatures)
            );
            assert_eq!(device.writes, [0, 1, 3, 3 | FAILED]);
        }
    }

    #[test]
    fn feature_refusal_reset_request_or_unexpected_status_never_reaches_driver_ok() {
        for status in [0, 3, 11 | 64, 11 | FAILED, 11 | DRIVER_OK, 11 | 16] {
            let mut device = Device::new();
            device.rejected_status = Some(status);
            assert_eq!(
                Startup::new().negotiate(&mut device, 1),
                Err(InitError::FeaturesRejected)
            );
            assert_eq!(device.writes, [0, 1, 3, 11, status | FAILED]);
        }
    }

    #[test]
    fn notification_extent_alignment_and_overflow() {
        assert_eq!(notification_address(0x1000, 10, 4, 2), Some(0x1008));
        for (base, length, multiplier, offset) in [
            (0x1000, 9, 4, 2),
            (0x1000, 16, 1, 2),
            (0x1000, 16, 3, 2),
            (0x1000, 16, 6, 2),
            (0x1000, 0, 0, 0),
            (0x1001, 2, 0, 0),
            (0, 2, 0, 0),
            (u64::MAX - 1, 8, 4, 1),
            (u64::MAX, 2, 0, 0),
            (0x1000, u32::MAX, u32::MAX, u16::MAX),
            (0x1000, u32::MAX, 1 << 31, u16::MAX),
        ] {
            assert_eq!(notification_address(base, length, multiplier, offset), None);
        }
        // Zero multiplier is permitted by the specification: all queues share it.
        assert_eq!(notification_address(0x1000, 2, 0, 7), Some(0x1000));
    }
}
