//! Single-port modern VirtIO 1.2 CS01 console, polling split-ring profile.
//! DMA storage is permanently reserved, including after failure or driver drop.

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use crate::virtio_profile::{self, CommonConfig, Startup};

pub const PCI_DEVICE_ID: u16 = 0x1043;
pub const FEATURES: u64 = virtio_profile::VIRTIO_F_VERSION_1;
const ENTRIES: usize = 8;
pub const BUFFER_BYTES: usize = 256;
/// Four restart attempts per permanent DMA owner, in addition to initial startup.
pub const RESTART_LIMIT: u8 = 4;

#[derive(Clone, Copy)]
#[repr(C)]
struct Descriptor {
    address: u64,
    length: u32,
    flags: u16,
    next: u16,
}
impl Descriptor {
    const EMPTY: Self = Self {
        address: 0,
        length: 0,
        flags: 0,
        next: 0,
    };
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Used {
    id: u32,
    length: u32,
}
#[repr(C, align(16))]
struct Ring {
    descriptors: [Descriptor; ENTRIES],
    available: [u16; ENTRIES + 3],
    padding: u16,
    used_flags: u16,
    used_index: u16,
    used: [Used; ENTRIES],
    used_event: u16,
}
impl Ring {
    const fn new() -> Self {
        let mut available = [0; ENTRIES + 3];
        available[0] = 1; // VIRTQ_AVAIL_F_NO_INTERRUPT: the profile polls.
        Self {
            descriptors: [Descriptor::EMPTY; ENTRIES],
            available,
            padding: 0,
            used_flags: 0,
            used_index: 0,
            used: [Used { id: 0, length: 0 }; ENTRIES],
            used_event: 0,
        }
    }
}
#[repr(C, align(4096))]
pub struct Dma {
    rx: Ring,
    tx: Ring,
    input: [u8; BUFFER_BYTES],
    output: [u8; BUFFER_BYTES],
}
impl Default for Dma {
    fn default() -> Self {
        Self::new()
    }
}
impl Dma {
    pub const fn new() -> Self {
        Self {
            rx: Ring::new(),
            tx: Ring::new(),
            input: [0; BUFFER_BYTES],
            output: [0; BUFFER_BYTES],
        }
    }
}

/// Capability regions admitted by the PCI owner, on the coherent identity DMA
/// reference. Console device config is unused: SIZE and MULTIPORT are declined.
#[derive(Clone, Copy)]
pub struct Regions {
    pub common: u64,
    pub notify: u64,
    pub notify_length: u32,
    pub notify_multiplier: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Startup,
    Queue,
    NotReady,
    Full,
    TooLong,
    Malformed,
    Timeout,
    OutputTooSmall,
}

pub struct Console {
    regions: Regions,
    dma: *mut Dma,
    startup: Startup,
    notify: [u64; 2],
    ready: bool,
    terminal: bool,
    tx_pending: bool,
    tx_length: usize,
    stopped: Option<bool>,
    removed: bool,
    restarts: u8,
    consumed: [u16; 2],
}

struct Config(u64);
impl Config {
    fn read<T: Copy>(&self, offset: u64) -> T {
        // SAFETY: Console construction requires the admitted, aligned common
        // region to remain mapped and exclusively owned for this driver's life.
        unsafe { read_volatile((self.0 + offset) as *const T) }
    }
    fn write<T>(&mut self, offset: u64, value: T) {
        // SAFETY: same retained common region; caller uses spec aligned offsets
        // and the single CPU coordinator serializes all register accesses.
        unsafe { write_volatile((self.0 + offset) as *mut T, value) }
    }
}
impl CommonConfig for Config {
    fn status(&mut self) -> u8 {
        self.read(20)
    }
    fn set_status(&mut self, value: u8) {
        self.write(20, value);
    }
    fn device_features(&mut self) -> u64 {
        self.write(0, 0u32);
        let low: u32 = self.read(4);
        self.write(0, 1u32);
        let high: u32 = self.read(4);
        u64::from(low) | (u64::from(high) << 32)
    }
    fn driver_features(&mut self) -> u64 {
        self.write(8, 0u32);
        let low: u32 = self.read(12);
        self.write(8, 1u32);
        let high: u32 = self.read(12);
        u64::from(low) | (u64::from(high) << 32)
    }
    fn set_driver_features(&mut self, value: u64) {
        self.write(8, 0u32);
        self.write(12, value as u32);
        self.write(8, 1u32);
        self.write(12, (value >> 32) as u32);
    }
}

impl Console {
    /// # Safety
    /// The PCI owner admitted modern console identity/capability extents and
    /// enabled bus mastering. Common is 8-aligned and at least 56 mapped bytes;
    /// notifications are mapped device memory. DMA is exclusive, identity mapped,
    /// coherent and permanently reserved, even after drop. Only one coordinator
    /// accesses this owner; no references to DMA may coexist with device access.
    pub unsafe fn new(regions: Regions, dma: &'static mut Dma) -> Self {
        Self {
            regions,
            dma,
            startup: Startup::new(),
            notify: [0; 2],
            ready: false,
            terminal: false,
            tx_pending: false,
            tx_length: 0,
            stopped: None,
            removed: false,
            restarts: 0,
            consumed: [0; 2],
        }
    }

    pub fn initialize(&mut self, reset_polls: usize) -> Result<(), Error> {
        if self.terminal {
            return Err(Error::NotReady);
        }
        self.terminal = true;
        let mut config = Config(self.regions.common);
        if self
            .startup
            .negotiate_features(&mut config, reset_polls, FEATURES)
            .is_err()
        {
            return Err(Error::Startup);
        }
        if self.configure(&mut config).is_err() {
            return self.fail(Error::Queue);
        }
        let status = virtio_profile::NEGOTIATED_STATUS | virtio_profile::DRIVER_OK;
        config.set_status(status);
        if config.status() != status {
            return self.fail(Error::Startup);
        }
        self.ready = true;
        self.notify_queue(0);
        Ok(())
    }

    fn configure(&mut self, config: &mut Config) -> Result<(), Error> {
        // SAFETY: negotiation observed reset, ending previous DMA access; this
        // sole owner initializes permanent memory before publishing addresses.
        unsafe {
            write_volatile(self.dma, Dma::new());
        }
        for index in 0..2 {
            config.write(22, index as u16);
            if config.read::<u16>(24) < ENTRIES as u16 || config.read::<u16>(28) != 0 {
                return Err(Error::Queue);
            }
            config.write(24, ENTRIES as u16);
            if config.read::<u16>(24) != ENTRIES as u16 {
                return Err(Error::Queue);
            }
            config.write(26, u16::MAX); // No MSI-X vector: polling only.
                                        // SAFETY: only raw addresses escape into the admitted queue registers.
            let ring = unsafe {
                if index == 0 {
                    addr_of_mut!((*self.dma).rx)
                } else {
                    addr_of_mut!((*self.dma).tx)
                }
            };
            // SAFETY: permanent ring, no CPU references overlap DMA accesses.
            unsafe {
                config.write(32, addr_of_mut!((*ring).descriptors) as u64);
                config.write(40, addr_of_mut!((*ring).available) as u64);
                config.write(48, addr_of_mut!((*ring).used_flags) as u64);
            }
            self.notify[index] = virtio_profile::notification_address(
                self.regions.notify,
                self.regions.notify_length,
                self.regions.notify_multiplier,
                config.read(30),
            )
            .ok_or(Error::Queue)?;
            config.write(28, 1u16);
            if config.read::<u16>(28) != 1 {
                return Err(Error::Queue);
            }
        }
        // SAFETY: RX buffer and descriptor are permanent; initialization occurs
        // before DRIVER_OK, with descriptor 0 the sole exposed RX descriptor.
        unsafe {
            write_volatile(
                addr_of_mut!((*self.dma).rx.descriptors[0]),
                Descriptor {
                    address: addr_of_mut!((*self.dma).input) as u64,
                    length: BUFFER_BYTES as u32,
                    flags: 2,
                    next: 0,
                },
            );
        }
        self.publish(0);
        Ok(())
    }

    fn notify_queue(&mut self, queue: usize) {
        fence(Ordering::SeqCst);
        // SAFETY: notification_address checked the 16-bit aligned capability
        // extent; construction retains its mapping, and only this owner writes.
        unsafe {
            write_volatile(self.notify[queue] as *mut u16, queue as u16);
        }
    }
    fn publish(&mut self, queue: usize) {
        // SAFETY: permanent DMA, only the coordinator writes available ring.
        unsafe {
            let ring = if queue == 0 {
                addr_of_mut!((*self.dma).rx)
            } else {
                addr_of_mut!((*self.dma).tx)
            };
            let index = read_volatile(addr_of_mut!((*ring).available[1]));
            write_volatile(
                addr_of_mut!((*ring).available[2 + usize::from(index) % ENTRIES]),
                0,
            );
            fence(Ordering::Release);
            write_volatile(addr_of_mut!((*ring).available[1]), index.wrapping_add(1));
        }
    }
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.ready = false;
        let mut config = Config(self.regions.common);
        let status = config.status();
        config.set_status(status | virtio_profile::FAILED);
        Err(error)
    }
    fn admitted(&mut self) -> Result<(), Error> {
        if !self.ready {
            return Err(Error::NotReady);
        }
        if Config(self.regions.common).status()
            != virtio_profile::NEGOTIATED_STATUS | virtio_profile::DRIVER_OK
        {
            return self.fail(Error::NotReady);
        }
        Ok(())
    }
    fn completion(&mut self, queue: usize) -> Result<Option<usize>, Error> {
        // SAFETY: device writes used state into permanent DMA. Volatile index
        // followed by acquire orders later used-element/buffer CPU reads.
        unsafe {
            let ring = if queue == 0 {
                addr_of_mut!((*self.dma).rx)
            } else {
                addr_of_mut!((*self.dma).tx)
            };
            let index = read_volatile(addr_of_mut!((*ring).used_index));
            let delta = index.wrapping_sub(self.consumed[queue]);
            if delta == 0 {
                return Ok(None);
            }
            if delta != 1 || (queue == 1 && !self.tx_pending) {
                return self.fail(Error::Malformed);
            }
            fence(Ordering::Acquire);
            let used = read_volatile(addr_of_mut!(
                (*ring).used[usize::from(self.consumed[queue]) % ENTRIES]
            ));
            let descriptor = read_volatile(addr_of_mut!((*ring).descriptors[0]));
            let address = if queue == 0 {
                addr_of_mut!((*self.dma).input) as u64
            } else {
                addr_of_mut!((*self.dma).output) as u64
            };
            if used.id != 0
                || used.length as usize > BUFFER_BYTES
                || (queue == 1 && used.length != 0)
                || descriptor.address != address
                || descriptor.flags != if queue == 0 { 2 } else { 0 }
                || descriptor.next != 0
                || descriptor.length as usize > BUFFER_BYTES
                || (queue == 0 && descriptor.length as usize != BUFFER_BYTES)
                || (queue == 1 && descriptor.length as usize != self.tx_length)
            {
                return self.fail(Error::Malformed);
            }
            Ok(Some(used.length as usize))
        }
    }
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.admitted()?;
        if bytes.is_empty() || bytes.len() > BUFFER_BYTES {
            return Err(Error::TooLong);
        }
        self.poll_transmit()?;
        if self.tx_pending {
            return Err(Error::Full);
        }
        // SAFETY: no pending descriptor owns output; completion was admitted
        // before reuse. Byte accesses are volatile; no DMA references escape.
        unsafe {
            for (index, value) in bytes.iter().copied().enumerate() {
                write_volatile(addr_of_mut!((*self.dma).output[index]), value);
            }
            write_volatile(
                addr_of_mut!((*self.dma).tx.descriptors[0]),
                Descriptor {
                    address: addr_of_mut!((*self.dma).output) as u64,
                    length: bytes.len() as u32,
                    flags: 0,
                    next: 0,
                },
            );
        }
        self.tx_length = bytes.len();
        self.tx_pending = true;
        self.publish(1);
        self.notify_queue(1);
        Ok(())
    }
    pub fn poll_transmit(&mut self) -> Result<bool, Error> {
        self.admitted()?;
        if self.completion(1)?.is_some() {
            self.consumed[1] = self.consumed[1].wrapping_add(1);
            self.tx_pending = false;
        }
        Ok(!self.tx_pending)
    }
    pub fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        self.admitted()?;
        let Some(length) = self.completion(0)? else {
            return Ok(0);
        };
        if output.len() < length {
            return Err(Error::OutputTooSmall);
        }
        // SAFETY: validated used completion returned the posted RX buffer to
        // CPU ownership; no repost occurs until all output bytes are copied.
        unsafe {
            for (index, value) in output.iter_mut().take(length).enumerate() {
                *value = read_volatile(addr_of_mut!((*self.dma).input[index]));
            }
        }
        self.consumed[0] = self.consumed[0].wrapping_add(1);
        self.publish(0);
        self.notify_queue(0);
        Ok(length)
    }
    /// Rearm only after an observed successful stop. Unknown reset outcomes,
    /// removal and an exhausted lifetime budget deny restart without device I/O.
    pub fn restart(&mut self, reset_polls: usize) -> Result<(), Error> {
        self.rearm()?;
        self.initialize(reset_polls)
    }

    fn rearm(&mut self) -> Result<(), Error> {
        if self.removed || self.stopped != Some(true) || self.restarts == RESTART_LIMIT {
            return Err(Error::NotReady);
        }
        self.restarts += 1;
        self.startup = Startup::new();
        self.terminal = false;
        self.stopped = None;
        self.tx_pending = false;
        self.tx_length = 0;
        self.consumed = [0; 2];
        Ok(())
    }

    /// Logical removal is sticky even if reset times out. DMA remains permanently
    /// reserved; the PCI owner must retain mappings until device access ceases.
    pub fn remove(&mut self, polls: usize) -> Result<(), Error> {
        self.removed = true;
        self.stop(polls)
    }

    /// One stop attempt per active lifecycle; observed reset admits a bounded
    /// restart. Timeout is sticky and never authorizes buffer reuse or release.
    pub fn stop(&mut self, polls: usize) -> Result<(), Error> {
        if let Some(stopped) = self.stopped {
            return if stopped { Ok(()) } else { Err(Error::Timeout) };
        }
        self.stopped = Some(false);
        self.ready = false;
        self.terminal = true;
        if self.startup.reset_failed() {
            return Err(Error::Timeout);
        }
        let mut config = Config(self.regions.common);
        config.set_status(0);
        for _ in 0..polls {
            if config.status() == 0 {
                fence(Ordering::Acquire);
                // SAFETY: observed terminal reset ended trusted-device DMA.
                // This sole owner retains the permanent page while scrubbing it.
                unsafe {
                    write_volatile(self.dma, Dma::new());
                }
                self.stopped = Some(true);
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(Error::Timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::boxed::Box;

    #[repr(C, align(8))]
    struct Common([u8; 56]);

    fn fixture() -> Console {
        let common = Box::leak(Box::new(Common([0; 56])));
        let notification = Box::leak(Box::new(0u16));
        let dma = Box::leak(Box::new(Dma::new()));
        // SAFETY: leaked host RAM acts as exclusive register/DMA storage;
        // tests serialize all device writes and never execute hardware I/O.
        let mut driver = unsafe {
            Console::new(
                Regions {
                    common: common.0.as_mut_ptr() as u64,
                    notify: notification as *mut u16 as u64,
                    notify_length: 2,
                    notify_multiplier: 0,
                },
                dma,
            )
        };
        let mut config = Config(driver.regions.common);
        config.write(24, ENTRIES as u16);
        // Fake selector is plain RAM; configure each queue separately using
        // the same backing registers with enable cleared between selections.
        config.write(28, 0u16);
        // Configure production queues through MMIO with queue_enable readback;
        // the fake selector does not bank registers, so invoke failure test
        // separately and construct the runtime RX descriptor below.
        driver.notify = [driver.regions.notify; 2];
        // SAFETY: no hardware access; sole fixture owns leaked DMA.
        unsafe {
            (*driver.dma).rx.descriptors[0] = Descriptor {
                address: addr_of_mut!((*driver.dma).input) as u64,
                length: BUFFER_BYTES as u32,
                flags: 2,
                next: 0,
            };
        }
        driver.publish(0);
        config.set_status(virtio_profile::NEGOTIATED_STATUS | virtio_profile::DRIVER_OK);
        driver.ready = true;
        driver.terminal = true;
        driver
    }

    fn complete(driver: &mut Console, queue: usize, id: u32, length: u32, delta: u16) {
        // SAFETY: fixture simulates one device used-ring publication while the
        // CPU coordinator is stopped; storage remains permanent and exclusive.
        unsafe {
            let ring = if queue == 0 {
                addr_of_mut!((*driver.dma).rx)
            } else {
                addr_of_mut!((*driver.dma).tx)
            };
            (*ring).used[usize::from(driver.consumed[queue]) % ENTRIES] = Used { id, length };
            (*ring).used_index = driver.consumed[queue].wrapping_add(delta);
        }
    }

    #[test]
    fn queue_layout_matches_split_ring_alignment() {
        assert_eq!(core::mem::size_of::<Dma>(), 4096);
        assert_eq!(core::mem::align_of::<Dma>(), 4096);
        assert_eq!(core::mem::offset_of!(Ring, descriptors), 0);
        assert_eq!(core::mem::offset_of!(Ring, available) % 2, 0);
        assert_eq!(core::mem::offset_of!(Ring, used_flags) % 4, 0);
        assert_eq!(
            core::mem::offset_of!(Ring, used),
            core::mem::offset_of!(Ring, used_flags) + 4
        );
    }

    #[test]
    fn transmit_exhaustion_completion_and_wrap_reuse() {
        let mut driver = fixture();
        assert_eq!(driver.write(&[]), Err(Error::TooLong));
        assert_eq!(driver.write(&[0; BUFFER_BYTES + 1]), Err(Error::TooLong));
        for index in 0..=u16::MAX as usize + 1 {
            assert_eq!(driver.write(b"console"), Ok(()));
            assert_eq!(driver.write(b"denied"), Err(Error::Full));
            // SAFETY: pending output is read only to verify denied reuse.
            unsafe {
                assert_eq!(&(&(*driver.dma).output)[..7], b"console");
            }
            complete(&mut driver, 1, 0, 0, 1);
            assert_eq!(driver.poll_transmit(), Ok(true));
            assert_eq!(driver.consumed[1], (index as u16).wrapping_add(1));
        }
    }

    #[test]
    fn receive_small_output_retains_completion_then_reposts_once() {
        let mut driver = fixture();
        // SAFETY: simulated device owns the posted receive buffer.
        unsafe {
            (&mut (*driver.dma).input)[..3].copy_from_slice(b"abc");
        }
        complete(&mut driver, 0, 0, 3, 1);
        assert_eq!(driver.read(&mut [0; 2]), Err(Error::OutputTooSmall));
        let mut output = [0; 3];
        assert_eq!(driver.read(&mut output), Ok(3));
        assert_eq!(&output, b"abc");
        assert_eq!(driver.read(&mut output), Ok(0));
        // SAFETY: fixture reads CPU-owned available index only.
        unsafe {
            assert_eq!((*driver.dma).rx.available[1], 2);
        }
    }

    #[test]
    fn malformed_used_state_quarantines_without_buffer_reuse() {
        for queue in 0..2 {
            for (id, length, delta) in [
                (1, 0, 1),
                (u32::MAX, 0, 1),
                (0, 257, 1),
                (0, 0, 2),
                (0, 0, u16::MAX),
            ] {
                let mut driver = fixture();
                driver.write(b"retained").unwrap();
                complete(&mut driver, queue, id, length, delta);
                let result = if queue == 0 {
                    driver.read(&mut [0; BUFFER_BYTES]).map(|_| ())
                } else {
                    driver.poll_transmit().map(|_| ())
                };
                assert_eq!(result, Err(Error::Malformed));
                assert_eq!(driver.write(b"denied"), Err(Error::NotReady));
                assert_eq!(driver.read(&mut [0; BUFFER_BYTES]), Err(Error::NotReady));
                // SAFETY: quarantine retains output storage without reuse.
                unsafe {
                    assert_eq!(&(&(*driver.dma).output)[..8], b"retained");
                }
            }
        }
    }

    #[test]
    fn duplicate_idle_completion_and_descriptor_corruption_fail_closed() {
        let mut driver = fixture();
        complete(&mut driver, 1, 0, 0, 1);
        assert_eq!(driver.poll_transmit(), Err(Error::Malformed));
        for field in 0..4 {
            let mut driver = fixture();
            driver.write(b"x").unwrap();
            // SAFETY: fixture injects corrupt device-visible descriptor state.
            unsafe {
                let descriptor = &mut (*driver.dma).tx.descriptors[0];
                match field {
                    0 => descriptor.address += 1,
                    1 => descriptor.flags = 2,
                    2 => descriptor.next = 1,
                    _ => descriptor.length = 257,
                }
            }
            complete(&mut driver, 1, 0, 0, 1);
            assert_eq!(driver.poll_transmit(), Err(Error::Malformed));
        }
        let mut driver = fixture();
        driver.write(b"x").unwrap();
        complete(&mut driver, 1, 0, 1, 1);
        assert_eq!(driver.poll_transmit(), Err(Error::Malformed));
    }

    #[test]
    fn reset_scrubs_only_after_acknowledgement_and_requires_explicit_restart() {
        for budget in [0, 1, 8] {
            let mut driver = fixture();
            driver.write(b"retained").unwrap();
            assert_eq!(
                driver.stop(budget),
                if budget == 0 {
                    Err(Error::Timeout)
                } else {
                    Ok(())
                }
            );
            assert_eq!(driver.write(b"denied"), Err(Error::NotReady));
            assert_eq!(driver.initialize(1), Err(Error::NotReady));
            // SAFETY: sole fixture reads retained DMA; only observed reset may scrub.
            unsafe {
                assert_eq!(
                    &(&(*driver.dma).output)[..8],
                    if budget == 0 { b"retained" } else { &[0; 8] }
                );
            }
        }
    }

    #[test]
    fn restart_requires_observed_reset_and_has_lifetime_budget() {
        let mut driver = fixture();
        driver.write(b"retained").unwrap();
        assert_eq!(driver.restart(1), Err(Error::NotReady));
        for attempt in 0..RESTART_LIMIT {
            assert_eq!(driver.stop(1), Ok(()));
            // Test the exact admission operation used by restart; successful
            // feature banking/queue selection remains a live transport check.
            assert_eq!(driver.rearm(), Ok(()));
            assert_eq!(driver.restarts, attempt + 1);
            assert_eq!(driver.consumed, [0; 2]);
            // SAFETY: terminal reset ended simulated DMA and scrubbed the page;
            // restart admission must preserve its scrubbed bytes.
            unsafe {
                assert_eq!((*driver.dma).output, [0; BUFFER_BYTES]);
            }
        }
        assert_eq!(driver.stop(1), Ok(()));
        Config(driver.regions.common).set_status(77);
        assert_eq!(driver.restart(1), Err(Error::NotReady));
        assert_eq!(Config(driver.regions.common).status(), 77);
        assert_eq!(driver.restarts, RESTART_LIMIT);
    }

    #[test]
    fn startup_reset_exhaustion_denies_lifecycle_io_and_preserves_bytes() {
        let mut driver = fixture();
        driver.write(b"retained").unwrap();
        // Model startup with retained firmware DMA; zero samples cannot prove reset.
        driver.terminal = false;
        assert_eq!(driver.initialize(0), Err(Error::Startup));
        for late_status in [77, 0] {
            Config(driver.regions.common).set_status(late_status);
            assert_eq!(driver.stop(8), Err(Error::Timeout));
            assert_eq!(driver.restart(8), Err(Error::NotReady));
            assert_eq!(driver.initialize(8), Err(Error::NotReady));
            assert_eq!(driver.write(b"denied"), Err(Error::NotReady));
            assert_eq!(Config(driver.regions.common).status(), late_status);
            // SAFETY: synchronous fixture verifies no scrubbing after unknown reset.
            unsafe {
                assert_eq!(&(&(*driver.dma).output)[..8], b"retained");
            }
        }
        Config(driver.regions.common).set_status(77);
        assert_eq!(driver.remove(8), Err(Error::Timeout));
        assert_eq!(Config(driver.regions.common).status(), 77);
    }

    #[test]
    fn unknown_reset_and_removal_deny_restart_without_io_even_after_late_zero() {
        for removed in [false, true] {
            let mut driver = fixture();
            driver.write(b"retained").unwrap();
            assert_eq!(
                if removed {
                    driver.remove(0)
                } else {
                    driver.stop(0)
                },
                Err(Error::Timeout)
            );
            for late_status in [77, 0] {
                Config(driver.regions.common).set_status(late_status);
                complete(&mut driver, 1, 0, 0, 1);
                assert_eq!(driver.stop(1), Err(Error::Timeout));
                assert_eq!(driver.restart(1), Err(Error::NotReady));
                assert_eq!(driver.poll_transmit(), Err(Error::NotReady));
                assert_eq!(Config(driver.regions.common).status(), late_status);
                // SAFETY: no denied operation may modify pending bytes.
                unsafe {
                    assert_eq!(&(&(*driver.dma).output)[..8], b"retained");
                }
            }
        }
        let mut driver = fixture();
        assert_eq!(driver.remove(1), Ok(()));
        Config(driver.regions.common).set_status(77);
        assert_eq!(driver.restart(1), Err(Error::NotReady));
        assert_eq!(driver.remove(1), Ok(()));
        assert_eq!(Config(driver.regions.common).status(), 77);
    }

    #[test]
    fn queue_admission_rejects_undersize_enabled_and_notification_extent() {
        for mode in 0..3 {
            let mut driver = fixture();
            let mut config = Config(driver.regions.common);
            config.write(24, if mode == 0 { 7u16 } else { 8 });
            config.write(28, if mode == 1 { 1u16 } else { 0 });
            if mode == 2 {
                driver.regions.notify_length = 1;
            }
            assert_eq!(driver.configure(&mut config), Err(Error::Queue));
        }
    }
}
