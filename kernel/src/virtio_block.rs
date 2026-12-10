//! Modern VirtIO 1.2 CS01 block profile: one sector/flush, one outstanding chain.
//! Permanent coherent identity-mapped DMA; polling never grants reclamation.
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use crate::storage_device::{SectorIo, SECTOR_BYTES};
use crate::virtio_profile::{self, CommonConfig, Startup};

pub const PCI_DEVICE_ID: u16 = 0x1042;
pub const FEATURES: u64 = virtio_profile::VIRTIO_F_VERSION_1 | (1 << 9); // FLUSH
pub const IO_POLLS: usize = 100_000;
pub const MAX_RESTARTS: u8 = 4;
const READY: u8 = virtio_profile::NEGOTIATED_STATUS | virtio_profile::DRIVER_OK;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NotReady,
    Initialization,
    Range,
    Busy,
    Timeout,
    MalformedCompletion,
    DeviceStatus(u8),
    RestartExhausted,
}

#[repr(C)]
#[derive(Clone, Copy, Eq, PartialEq)]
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
#[repr(C)]
struct Available {
    flags: u16,
    index: u16,
    ring: [u16; 8],
    event: u16,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct UsedElement {
    id: u32,
    length: u32,
}
#[repr(C)]
struct Used {
    flags: u16,
    index: u16,
    ring: [UsedElement; 8],
    event: u16,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    kind: u32,
    reserved: u32,
    sector: u64,
}

/// Must remain pinned forever once handed to the device, including after drop.
#[repr(C, align(4096))]
pub struct QueueMemory {
    descriptors: [Descriptor; 8],
    available: Available,
    used: Used,
    header: Header,
    data: [u8; SECTOR_BYTES],
    status: u8,
}
impl QueueMemory {
    pub const fn new() -> Self {
        Self {
            descriptors: [Descriptor::EMPTY; 8],
            available: Available {
                flags: 1,
                index: 0,
                ring: [0; 8],
                event: 0,
            },
            used: Used {
                flags: 0,
                index: 0,
                ring: [UsedElement { id: 0, length: 0 }; 8],
                event: 0,
            },
            header: Header {
                kind: 0,
                reserved: 0,
                sector: 0,
            },
            data: [0; SECTOR_BYTES],
            status: 0xff,
        }
    }
}
impl Default for QueueMemory {
    fn default() -> Self {
        Self::new()
    }
}

/// Adapter boundary. Queue addresses are permanent, aligned identity DMA addresses.
pub trait Transport: CommonConfig {
    fn capacity(&mut self) -> Option<u64>;
    /// # Safety
    /// All addresses must designate aligned, permanently pinned, exclusively
    /// owned coherent DMA queue storage with the layout selected by this profile.
    /// Ownership remains reserved even if publication fails or this owner drops.
    unsafe fn configure_queue(&mut self, descriptors: u64, available: u64, used: u64) -> bool;
    fn notify(&mut self);
}

pub struct BlockDevice<T> {
    transport: T,
    memory: *mut QueueMemory,
    startup: Startup,
    ready: bool,
    busy: bool,
    capacity: u64,
    index: u16,
    restart_attempts: u8,
    removed: bool,
    stopped: Option<bool>,
}
impl<T: Transport> BlockDevice<T> {
    /// The static borrow is consumed: drop never frees or recycles exposed DMA.
    pub fn new(memory: &'static mut QueueMemory, transport: T) -> Self {
        Self {
            transport,
            memory,
            startup: Startup::new(),
            ready: false,
            busy: false,
            capacity: 0,
            index: 0,
            restart_attempts: 0,
            removed: false,
            stopped: None,
        }
    }
    pub fn capacity_sectors(&self) -> u64 {
        self.capacity
    }
    pub fn initialize(&mut self, polls: usize) -> Result<(), Error> {
        if self.removed || self.stopped == Some(false) {
            return Err(Error::NotReady);
        }
        if self
            .startup
            .negotiate_features(&mut self.transport, polls, FEATURES)
            .is_err()
        {
            self.ready = false;
            return Err(Error::Initialization);
        }
        // RO is a device property even when not negotiated: this writable profile rejects it.
        if self.transport.device_features() & (1 << 5) != 0 {
            return self.fail(Error::Initialization);
        }
        let Some(capacity) = self.transport.capacity().filter(|value| *value != 0) else {
            return self.fail(Error::Initialization);
        };
        // SAFETY: consumed static borrow owns this pinned coherent DMA page exclusively;
        // startup reset completed before any queue addresses were exposed. No IRQ accesses it.
        let configured = unsafe {
            write_volatile(self.memory, QueueMemory::new());
            self.transport.configure_queue(
                addr_of_mut!((*self.memory).descriptors) as u64,
                addr_of_mut!((*self.memory).available) as u64,
                addr_of_mut!((*self.memory).used) as u64,
            )
        };
        if !configured {
            return self.fail(Error::Initialization);
        }
        self.transport.set_status(READY);
        if self.transport.status() != READY {
            return self.fail(Error::Initialization);
        }
        self.capacity = capacity;
        self.ready = true;
        Ok(())
    }
    fn fail<R>(&mut self, error: Error) -> Result<R, Error> {
        self.ready = false;
        let status = self.transport.status();
        self.transport.set_status(status | virtio_profile::FAILED);
        Err(error)
    }
    /// Reset is terminal. Unknown quiescence preserves all bytes and ownership.
    pub fn stop(&mut self, polls: usize) -> bool {
        if let Some(outcome) = self.stopped {
            return outcome;
        }
        self.stopped = Some(false);
        self.ready = false;
        if self.startup.reset_failed() {
            return false;
        }
        self.transport.set_status(0);
        for _ in 0..polls {
            if self.transport.status() == 0 {
                fence(Ordering::Acquire);
                // SAFETY: terminal reset readback proves the trusted device stopped DMA.
                // The consumed permanent allocation remains owned; only its bytes are scrubbed.
                unsafe {
                    write_volatile(self.memory, QueueMemory::new());
                }
                self.busy = false;
                self.index = 0;
                self.stopped = Some(true);
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }
    /// Reuse the same permanent allocation only after observed terminal reset.
    /// Failed quiescence never re-arms startup or permits CPU buffer reuse.
    pub fn restart(&mut self, polls: usize) -> Result<(), Error> {
        if self.removed {
            return Err(Error::NotReady);
        }
        if self.stopped == Some(false) {
            return Err(Error::Timeout);
        }
        if self.restart_attempts == MAX_RESTARTS {
            return Err(Error::RestartExhausted);
        }
        self.restart_attempts += 1;
        if !self.stop(polls) {
            return Err(Error::Timeout);
        }
        self.stopped = None;
        self.startup = Startup::new();
        self.initialize(polls)
    }
    /// Detach the software owner. Even a successful reset retains the permanent
    /// page; failure additionally leaves device-owned contents quarantined.
    pub fn remove(&mut self, polls: usize) -> bool {
        if self.removed {
            return false;
        }
        self.removed = true;
        self.stop(polls)
    }

    fn request(
        &mut self,
        kind: u32,
        sector: u64,
        input: Option<&[u8; SECTOR_BYTES]>,
        output: Option<&mut [u8; SECTOR_BYTES]>,
        polls: usize,
    ) -> Result<(), Error> {
        if !self.ready {
            return Err(Error::NotReady);
        }
        if self.transport.status() != READY {
            return self.fail(Error::NotReady);
        }
        if self.busy {
            return Err(Error::Busy);
        }
        if kind != 4 && sector >= self.capacity {
            return Err(Error::Range);
        }
        self.busy = true;
        // SAFETY: sole CPU owner; previous completion transferred all descriptors back.
        // The DMA page is permanent. Release precedes publication; Acquire follows completion.
        // Malformed completion/timeout quarantines without touching device-owned bytes.
        unsafe {
            let m = self.memory;
            if read_volatile(addr_of_mut!((*m).used.index)) != self.index {
                return self.fail(Error::MalformedCompletion);
            }
            write_volatile(
                addr_of_mut!((*m).header),
                Header {
                    kind,
                    reserved: 0,
                    sector,
                },
            );
            write_volatile(addr_of_mut!((*m).status), 0xff);
            if let Some(data) = input {
                write_volatile(addr_of_mut!((*m).data), *data);
            }
            let descriptors = [
                Descriptor {
                    address: addr_of_mut!((*m).header) as u64,
                    length: 16,
                    flags: 1,
                    next: if kind == 4 { 2 } else { 1 },
                },
                Descriptor {
                    address: addr_of_mut!((*m).data) as u64,
                    length: 512,
                    flags: if kind == 0 { 3 } else { 1 },
                    next: 2,
                },
                Descriptor {
                    address: addr_of_mut!((*m).status) as u64,
                    length: 1,
                    flags: 2,
                    next: 0,
                },
            ];
            for (i, descriptor) in descriptors.into_iter().enumerate() {
                write_volatile(addr_of_mut!((*m).descriptors[i]), descriptor);
            }
            write_volatile(
                addr_of_mut!((*m).available.ring[usize::from(self.index % 8)]),
                0,
            );
            fence(Ordering::Release);
            write_volatile(
                addr_of_mut!((*m).available.index),
                self.index.wrapping_add(1),
            );
            fence(Ordering::SeqCst);
            self.transport.notify();
            for _ in 0..polls {
                if self.transport.status() != READY {
                    return self.fail(Error::NotReady);
                }
                let used = read_volatile(addr_of_mut!((*m).used.index));
                if used == self.index {
                    core::hint::spin_loop();
                    continue;
                }
                fence(Ordering::Acquire);
                let element =
                    read_volatile(addr_of_mut!((*m).used.ring[usize::from(self.index % 8)]));
                let status = read_volatile(addr_of_mut!((*m).status));
                // Failed reads may have written only the status byte.
                let expected = if kind == 0 && status == 0 { 513 } else { 1 };
                if descriptors.iter().enumerate().any(|(index, expected)| {
                    read_volatile(addr_of_mut!((*m).descriptors[index])) != *expected
                }) || used.wrapping_sub(self.index) != 1
                    || element.id != 0
                    || element.length != expected
                {
                    return self.fail(Error::MalformedCompletion);
                }
                self.index = used;
                self.busy = false;
                if status != 0 {
                    return self.fail(Error::DeviceStatus(status));
                }
                if let Some(data) = output {
                    *data = read_volatile(addr_of_mut!((*m).data));
                }
                return Ok(());
            }
        }
        self.fail(Error::Timeout)
    }
}
impl<T: Transport> SectorIo for BlockDevice<T> {
    type Error = Error;
    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), Error> {
        self.request(0, u64::from(lba), None, Some(output), IO_POLLS)
    }
    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), Error> {
        self.request(1, u64::from(lba), Some(data), None, IO_POLLS)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.request(4, 0, None, None, IO_POLLS)
    }
}

/// Modern PCI MMIO adapter; polling deliberately suppresses queue interrupts.
pub struct PciTransport {
    common: u64,
    device: u64,
    notify_base: u64,
    notify_length: u32,
    multiplier: u32,
    notification: u64,
}
impl PciTransport {
    /// # Safety
    /// Caller admits the full common (56 bytes), device (8 bytes) and notify BAR
    /// ranges and reserves exclusive device ownership permanently. The selected
    /// QEMU TCG profile must provide working identity-mapped volatile MMIO; this
    /// constructor does not establish physical-platform PAT/MTRR cache attributes.
    /// DMA must be coherent, trusted and identity-addressed on the reference x86_64 VM.
    pub unsafe fn new(
        common: u64,
        device: u64,
        notify: u64,
        notify_length: u32,
        notify_multiplier: u32,
    ) -> Option<Self> {
        if common == 0
            || !common.is_multiple_of(8)
            || common.checked_add(55).is_none()
            || device == 0
            || !device.is_multiple_of(4)
            || device.checked_add(7).is_none()
        {
            return None;
        }
        Some(Self {
            common,
            device,
            notify_base: notify,
            notify_length,
            multiplier: notify_multiplier,
            notification: 0,
        })
    }
    fn read<T: Copy>(&self, offset: u64) -> T {
        // SAFETY: constructor's admitted aligned region, serialized by exclusive owner.
        unsafe { read_volatile((self.common + offset) as *const T) }
    }
    fn write<T>(&mut self, offset: u64, value: T) {
        // SAFETY: constructor's admitted aligned region, serialized by exclusive owner.
        unsafe {
            write_volatile((self.common + offset) as *mut T, value);
        }
    }
    fn features(&mut self, select: u64, value: u64) -> u64 {
        self.write(select, 0u32);
        let low: u32 = self.read(value);
        self.write(select, 1u32);
        u64::from(low) | (u64::from(self.read::<u32>(value)) << 32)
    }
}
impl CommonConfig for PciTransport {
    fn status(&mut self) -> u8 {
        self.read(20)
    }
    fn set_status(&mut self, value: u8) {
        self.write(20, value);
    }
    fn device_features(&mut self) -> u64 {
        self.features(0, 4)
    }
    fn driver_features(&mut self) -> u64 {
        self.features(8, 12)
    }
    fn set_driver_features(&mut self, value: u64) {
        self.write(8, 0u32);
        self.write(12, value as u32);
        self.write(8, 1u32);
        self.write(12, (value >> 32) as u32);
    }
}
impl Transport for PciTransport {
    fn capacity(&mut self) -> Option<u64> {
        for _ in 0..3 {
            let generation: u8 = self.read(21);
            // SAFETY: admitted device region contains capacity's two aligned u32 fields.
            let capacity = unsafe {
                u64::from(read_volatile(self.device as *const u32))
                    | (u64::from(read_volatile((self.device + 4) as *const u32)) << 32)
            };
            if generation == self.read::<u8>(21) {
                return Some(capacity);
            }
        }
        None
    }
    unsafe fn configure_queue(&mut self, descriptors: u64, available: u64, used: u64) -> bool {
        self.write(22, 0u16);
        if self.read::<u16>(24) < 8 || self.read::<u16>(28) != 0 {
            return false;
        }
        let Some(notification) = virtio_profile::notification_address(
            self.notify_base,
            self.notify_length,
            self.multiplier,
            self.read(30),
        ) else {
            return false;
        };
        self.notification = notification;
        self.write(24, 8u16);
        self.write(26, u16::MAX);
        self.write(32, descriptors);
        self.write(40, available);
        self.write(48, used);
        fence(Ordering::SeqCst);
        self.write(28, 1u16);
        self.read::<u16>(28) == 1 && self.read::<u16>(24) == 8
    }
    fn notify(&mut self) {
        // SAFETY: configure_queue admitted a bounded aligned 16-bit notification.
        if self.notification != 0 {
            // SAFETY: configure_queue admitted this bounded aligned notification.
            unsafe {
                write_volatile(self.notification as *mut u16, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::boxed::Box;

    struct Device {
        status: u8,
        selected: u64,
        offered: u64,
        memory: *mut QueueMemory,
        complete: bool,
        delta: u16,
        id: u32,
        length: Option<u32>,
        result: u8,
        reset_stuck: bool,
        capacity: Option<u64>,
        queue_ok: bool,
        notifications: usize,
        corrupt_descriptor: bool,
        status_writes: usize,
        status_reads: usize,
    }
    impl Device {
        fn new(memory: *mut QueueMemory) -> Self {
            Self {
                status: 0,
                selected: 0,
                offered: FEATURES,
                memory,
                complete: true,
                delta: 1,
                id: 0,
                length: None,
                result: 0,
                reset_stuck: false,
                capacity: Some(64),
                queue_ok: true,
                notifications: 0,
                corrupt_descriptor: false,
                status_writes: 0,
                status_reads: 0,
            }
        }
    }
    impl CommonConfig for Device {
        fn status(&mut self) -> u8 {
            self.status_reads += 1;
            self.status
        }
        fn set_status(&mut self, value: u8) {
            self.status_writes += 1;
            if value != 0 || !self.reset_stuck {
                self.status = value;
            }
        }
        fn device_features(&mut self) -> u64 {
            self.offered
        }
        fn driver_features(&mut self) -> u64 {
            self.selected
        }
        fn set_driver_features(&mut self, value: u64) {
            self.selected = value;
        }
    }
    impl Transport for Device {
        fn capacity(&mut self) -> Option<u64> {
            self.capacity
        }
        unsafe fn configure_queue(&mut self, desc: u64, avail: u64, used: u64) -> bool {
            // SAFETY: test owns its leaked RAM fixture; no asynchronous actor accesses it.
            unsafe {
                assert_eq!(desc, addr_of_mut!((*self.memory).descriptors) as u64);
                assert_eq!(avail, addr_of_mut!((*self.memory).available) as u64);
                assert_eq!(used, addr_of_mut!((*self.memory).used) as u64);
            }
            self.queue_ok
        }
        fn notify(&mut self) {
            self.notifications += 1;
            if !self.complete {
                return;
            }
            // SAFETY: synchronous emulated device owns the published fixture descriptors.
            unsafe {
                let m = &mut *self.memory;
                assert_eq!(m.descriptors[0].length, 16);
                assert_eq!(m.descriptors[0].flags, 1);
                assert_eq!(m.header.reserved, 0);
                assert_eq!(m.descriptors[2].flags, 2);
                assert_eq!(m.descriptors[2].length, 1);
                let read = m.header.kind == 0;
                if read {
                    assert_eq!(m.descriptors[1].flags, 3);
                    m.data.fill(0xa5);
                }
                if m.header.kind == 1 {
                    assert_eq!(m.descriptors[1].flags, 1);
                }
                assert_eq!(
                    m.descriptors[0].next,
                    if m.header.kind == 4 { 2 } else { 1 }
                );
                if self.corrupt_descriptor {
                    m.descriptors[1].length = 4096;
                }
                m.status = self.result;
                let old = m.used.index;
                m.used.ring[usize::from(old % 8)] = UsedElement {
                    id: self.id,
                    length: self
                        .length
                        .unwrap_or(if read && self.result == 0 { 513 } else { 1 }),
                };
                m.used.index = old.wrapping_add(self.delta);
            }
        }
    }
    fn fixture() -> BlockDevice<Device> {
        let memory = Box::leak(Box::new(QueueMemory::new()));
        let device = Device::new(memory);
        BlockDevice::new(memory, device)
    }
    #[test]
    fn read_write_flush_and_wrapping_rings_use_real_wire_layout() {
        assert_eq!(core::mem::size_of::<QueueMemory>(), 4096);
        let mut driver = fixture();
        assert_eq!(driver.initialize(1), Ok(()));
        assert_eq!(driver.transport.selected, FEATURES);
        assert_eq!(driver.capacity_sectors(), 64);
        let mut output = [0; 512];
        driver.index = u16::MAX;
        // SAFETY: fixture has no outstanding DMA and this seeds the wrap boundary.
        unsafe {
            (*driver.memory).used.index = u16::MAX;
        }
        driver.read(63, &mut output).unwrap();
        assert_eq!(output, [0xa5; 512]);
        assert_eq!(driver.index, 0);
        driver.write(0, &[0x6b; 512]).unwrap();
        // SAFETY: synchronous fixture completed ownership transfer.
        unsafe {
            assert_eq!((*driver.memory).data, [0x6b; 512]);
        }
        driver.flush().unwrap();
        assert_eq!(driver.transport.notifications, 3);
    }
    #[test]
    fn admission_denials_preserve_output_and_do_not_publish() {
        let mut driver = fixture();
        let mut output = [0x11; 512];
        assert_eq!(driver.read(0, &mut output), Err(Error::NotReady));
        driver.initialize(1).unwrap();
        assert_eq!(driver.read(64, &mut output), Err(Error::Range));
        driver.busy = true;
        assert_eq!(driver.flush(), Err(Error::Busy));
        assert_eq!(driver.transport.notifications, 0);
        assert_eq!(output, [0x11; 512]);
    }
    #[test]
    fn initialization_rejects_missing_features_readonly_bad_geometry_and_queue() {
        for case in 0..6 {
            let mut driver = fixture();
            match case {
                0 => driver.transport.offered &= !(1 << 9),
                1 => driver.transport.offered &= !(1 << 32),
                2 => driver.transport.offered |= 1 << 5,
                3 => driver.transport.capacity = None,
                4 => driver.transport.capacity = Some(0),
                _ => driver.transport.queue_ok = false,
            }
            assert_eq!(driver.initialize(1), Err(Error::Initialization));
            assert!(!driver.ready);
            assert_ne!(driver.transport.status & virtio_profile::FAILED, 0);
            assert_eq!(driver.flush(), Err(Error::NotReady));
            assert_eq!(driver.transport.notifications, 0);
            assert_eq!(driver.initialize(1), Err(Error::Initialization));
        }
    }
    #[test]
    fn malformed_ids_indices_lengths_and_status_quarantine_without_copy() {
        for (delta, id, length, result) in [
            (2, 0, 513, 0),
            (1, 1, 513, 0),
            (1, u32::MAX, 513, 0),
            (1, 0, 512, 0),
            (1, 0, 514, 0),
            (1, 0, u32::MAX, 0),
            (1, 0, 1, 1),
            (1, 0, 1, 2),
            (1, 0, 1, 0xff),
        ] {
            let mut driver = fixture();
            driver.initialize(1).unwrap();
            driver.transport.delta = delta;
            driver.transport.id = id;
            driver.transport.length = Some(length);
            driver.transport.result = result;
            let mut output = [0x11; 512];
            assert!(driver.read(0, &mut output).is_err());
            assert_eq!(output, [0x11; 512]);
            assert_eq!(driver.flush(), Err(Error::NotReady));
            assert_eq!(driver.transport.notifications, 1);
        }
    }
    #[test]
    fn timeout_and_late_completion_preserve_dma_until_confirmed_terminal_reset() {
        for polls in [0, 1, 4] {
            let mut driver = fixture();
            driver.initialize(1).unwrap();
            driver.transport.complete = false;
            assert_eq!(
                driver.request(1, 0, Some(&[0x6b; 512]), None, polls),
                Err(Error::Timeout)
            );
            assert!(driver.busy);
            driver.transport.reset_stuck = true;
            assert!(!driver.stop(4));
            // SAFETY: inspect quarantined test RAM; no asynchronous DMA actor exists.
            unsafe {
                assert_eq!((*driver.memory).data, [0x6b; 512]);
            }
            driver.transport.complete = true;
            driver.transport.notify(); // delayed completion never re-arms CPU reuse
            assert_eq!(driver.flush(), Err(Error::NotReady));
            driver.transport.reset_stuck = false;
            let writes = driver.transport.status_writes;
            let reads = driver.transport.status_reads;
            driver.transport.status = 0; // late reset cannot upgrade the failed stop
            assert!(!driver.stop(1));
            assert_eq!(driver.restart(1), Err(Error::Timeout));
            assert!(!driver.remove(1));
            assert!(!driver.remove(1));
            assert_eq!(driver.transport.status_writes, writes);
            assert_eq!(driver.transport.status_reads, reads);
            assert!(driver.busy);
            // SAFETY: quarantined fixture remains permanently owned and unchanged.
            unsafe {
                assert_eq!((*driver.memory).data, [0x6b; 512]);
            }
            assert_eq!(driver.initialize(1), Err(Error::NotReady));
        }
    }
    #[test]
    fn startup_reset_exhaustion_denies_every_later_lifecycle_without_io() {
        for polls in [0, 1, 4] {
            let mut driver = fixture();
            driver.transport.status = READY;
            driver.transport.reset_stuck = true;
            // SAFETY: unpublished host fixture seeds retained firmware-owned bytes.
            unsafe {
                (*driver.memory).data.fill(0x6b);
            }
            assert_eq!(driver.initialize(polls), Err(Error::Initialization));
            let io = (
                driver.transport.status_reads,
                driver.transport.status_writes,
            );
            driver.transport.reset_stuck = false;
            for late_status in [READY, 0] {
                driver.transport.status = late_status;
                assert!(!driver.stop(8));
                assert_eq!(driver.restart(8), Err(Error::Timeout));
                assert_eq!(driver.initialize(8), Err(Error::NotReady));
                assert_eq!(driver.flush(), Err(Error::NotReady));
                assert_eq!(
                    (
                        driver.transport.status_reads,
                        driver.transport.status_writes
                    ),
                    io
                );
                assert_eq!(driver.transport.notifications, 0);
                // SAFETY: unknown reset must preserve this permanent fixture page.
                unsafe {
                    assert_eq!((*driver.memory).data, [0x6b; 512]);
                }
            }
            assert!(!driver.remove(8));
            assert_eq!(driver.restart(8), Err(Error::NotReady));
            assert_eq!(
                (
                    driver.transport.status_reads,
                    driver.transport.status_writes
                ),
                io
            );
        }
    }
    #[test]
    fn duplicate_idle_completion_fails_before_republishing() {
        let mut driver = fixture();
        driver.initialize(1).unwrap();
        driver.flush().unwrap();
        // SAFETY: synchronous fixture injects an invalid duplicate used entry.
        unsafe {
            (*driver.memory).used.index = 2;
        }
        assert_eq!(driver.flush(), Err(Error::MalformedCompletion));
        assert_eq!(driver.transport.notifications, 1);
    }
    #[test]
    fn pci_adapter_programs_admitted_queue_and_checks_notify_extent() {
        for case in 0..4 {
            let mut common = [0u64; 7];
            let mut capacity = [64u32, 1];
            let mut notification = [0xffffu16; 2];
            // SAFETY: aligned host arrays provide the exact admitted register ranges;
            // fixture lives through every adapter access, without concurrent actors.
            let mut transport = unsafe {
                PciTransport::new(
                    common.as_mut_ptr() as u64,
                    capacity.as_mut_ptr() as u64,
                    notification.as_mut_ptr() as u64,
                    if case == 3 { 1 } else { 4 },
                    0,
                )
                .unwrap()
            };
            transport.notify(); // Unconfigured notification is a no-op.
            assert_eq!(notification[0], 0xffff);
            transport.write(24, if case == 1 { 7u16 } else { 8u16 });
            if case == 2 {
                transport.write(28, 1u16);
            }
            let queue = Box::leak(Box::new(QueueMemory::new()));
            let descriptors = addr_of_mut!(queue.descriptors) as u64;
            let available = addr_of_mut!(queue.available) as u64;
            let used = addr_of_mut!(queue.used) as u64;
            // SAFETY: permanently pinned aligned queue fields provide the required
            // layout; register-only host fixture has no device or DMA actor.
            assert_eq!(
                unsafe { transport.configure_queue(descriptors, available, used) },
                case == 0
            );
            assert_eq!(transport.capacity(), Some((1u64 << 32) + 64));
            if case == 0 {
                assert_eq!(transport.read::<u64>(32), descriptors);
                assert_eq!(transport.read::<u64>(40), available);
                assert_eq!(transport.read::<u64>(48), used);
                assert_eq!(transport.read::<u16>(26), u16::MAX);
                transport.notify();
                assert_eq!(notification, [0, 0xffff]);
            }
        }
    }
    #[test]
    fn unexpected_device_status_permanently_denies_request_reuse() {
        let mut driver = fixture();
        driver.initialize(1).unwrap();
        driver.transport.status |= 64;
        assert_eq!(driver.flush(), Err(Error::NotReady));
        driver.transport.status = READY;
        assert_eq!(driver.flush(), Err(Error::NotReady));
        assert_eq!(driver.transport.notifications, 0);
    }
    #[test]
    fn restart_requires_quiescence_and_reuses_one_permanent_page() {
        let mut driver = fixture();
        driver.initialize(1).unwrap();
        driver.transport.reset_stuck = true;
        assert_eq!(driver.restart(2), Err(Error::Timeout));
        assert_eq!(driver.flush(), Err(Error::NotReady));
        let writes = driver.transport.status_writes;
        driver.transport.reset_stuck = false;
        driver.transport.status = 0;
        assert_eq!(driver.restart(1), Err(Error::Timeout));
        assert_eq!(driver.transport.status_writes, writes);
        let mut driver = fixture();
        driver.initialize(1).unwrap();
        let page = driver.memory;
        for _ in 0..MAX_RESTARTS {
            driver.restart(1).unwrap();
            assert_eq!(driver.memory, page);
            assert_eq!(driver.index, 0);
            driver.flush().unwrap();
        }
        assert_eq!(driver.restart(1), Err(Error::RestartExhausted));
        assert!(driver.remove(1));
        assert!(!driver.remove(1));
        assert_eq!(driver.restart(1), Err(Error::NotReady));
        assert_eq!(driver.initialize(1), Err(Error::NotReady));
        assert_eq!(driver.flush(), Err(Error::NotReady));
        // SAFETY: leaked test page remains valid after software owner removal.
        unsafe {
            assert_eq!((*page).available.index, 0);
            assert_eq!((*page).data, [0; 512]);
        }
    }
    #[test]
    fn changed_fixed_descriptor_chain_cannot_authorize_completion_copy() {
        let mut driver = fixture();
        driver.initialize(1).unwrap();
        driver.transport.corrupt_descriptor = true;
        let mut output = [0x11; 512];
        assert_eq!(driver.read(0, &mut output), Err(Error::MalformedCompletion));
        assert_eq!(output, [0x11; 512]);
        assert_eq!(driver.flush(), Err(Error::NotReady));
    }
}
