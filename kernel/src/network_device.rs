use core::{
    ptr::{addr_of, addr_of_mut, read_volatile, write_volatile},
    sync::atomic::{fence, AtomicBool, AtomicU64, Ordering},
};

use crate::{arch, serial};
use kernel::{
    dma_buffer::PinnedBuffer,
    frame_grant::{QueuePin, QUEUE_PAGES},
    permanent_dma::{DmaClaim, PermanentDma},
    rx_queue::{RxBatch, RxCompletion, RX_BUFFER_BYTES, RX_HEADER_BYTES, RX_MAX_FRAME},
    tx_queue::{TxQueue, TX_RING_SIZE},
    virtio_profile::{self, CommonConfig},
};

#[path = "network_dma.rs"]
mod dma_frames;
use dma_frames::DriverFrames;

pub const MAX_FRAME: usize = RX_MAX_FRAME;

const PCI_CONFIG_ADDRESS: u16 = 0x0cf8;
const PCI_CONFIG_DATA: u16 = 0x0cfc;
const PCI_VENDOR_VIRTIO: u16 = 0x1af4;

const VIRTIO_STATUS_FAILED: u8 = virtio_profile::FAILED;
const VIRTQ_DESC_F_WRITE: u16 = 2;
// VirtIO 1.x always includes the little-endian num_buffers field. The older
// 10-byte layout exists only for a legacy interface without mergeable buffers.
const VIRTIO_NET_HEADER_BYTES: usize = RX_HEADER_BYTES;
const VIRTQUEUE_SIZE: usize = TX_RING_SIZE;
#[cfg(feature = "network-test-faults")]
pub const VIRTIO_QUEUE_CAPACITY: usize = VIRTQUEUE_SIZE;
const VIRTIO_BUFFER_BYTES: usize = RX_BUFFER_BYTES;
const VIRTIO_RX_QUEUE: u16 = 0;
const VIRTIO_TX_QUEUE: u16 = 1;
const VIRTIO_POLL_LIMIT: usize = 800_000;
const VIRTIO_RESET_POLL_LIMIT: usize = 100_000;
const VIRTIO_RECOVERY_POLL_INTERVAL: usize = 32_768;
// Finite restart admission also bounds fresh DMA peer identities per device.
const VIRTIO_RESTART_LIMIT: usize = 4;
pub const VIRTIO_MSIX_VECTOR: usize = 0x30;
const X86_MSI_ADDRESS: u32 = 0xfee0_0000;

const COMMON_DEVICE_FEATURE_SELECT: usize = 0;
const COMMON_DEVICE_FEATURE: usize = 4;
const COMMON_DRIVER_FEATURE_SELECT: usize = 8;
const COMMON_DRIVER_FEATURE: usize = 12;
const COMMON_DEVICE_STATUS: usize = 20;
const COMMON_CONFIG_GENERATION: usize = 21;
const COMMON_QUEUE_SELECT: usize = 22;
const COMMON_QUEUE_SIZE: usize = 24;
const COMMON_QUEUE_MSIX_VECTOR: usize = 26;
const COMMON_QUEUE_ENABLE: usize = 28;
const COMMON_QUEUE_NOTIFY_OFF: usize = 30;
const COMMON_QUEUE_DESC: usize = 32;
const COMMON_QUEUE_DRIVER: usize = 40;
const COMMON_QUEUE_DEVICE: usize = 48;

const NE2000_IO_BASE: u16 = 0x300;
const NE2000_DATA_PORT: u16 = NE2000_IO_BASE + 0x10;
const NE2000_RESET_PORT: u16 = NE2000_IO_BASE + 0x1f;
const NE2000_TX_PAGE: u8 = 0x40;
const NE2000_RX_START: u8 = 0x46;
const NE2000_RX_STOP: u8 = 0x80;
const NE2000_POLL_LIMIT: usize = 800_000;

const NE2000_CR: u16 = NE2000_IO_BASE;
const NE2000_PSTART: u16 = NE2000_IO_BASE + 0x01;
const NE2000_PSTOP: u16 = NE2000_IO_BASE + 0x02;
const NE2000_BNRY: u16 = NE2000_IO_BASE + 0x03;
const NE2000_TPSR: u16 = NE2000_IO_BASE + 0x04;
const NE2000_TBCR0: u16 = NE2000_IO_BASE + 0x05;
const NE2000_TBCR1: u16 = NE2000_IO_BASE + 0x06;
const NE2000_ISR: u16 = NE2000_IO_BASE + 0x07;
const NE2000_RSAR0: u16 = NE2000_IO_BASE + 0x08;
const NE2000_RSAR1: u16 = NE2000_IO_BASE + 0x09;
const NE2000_RBCR0: u16 = NE2000_IO_BASE + 0x0a;
const NE2000_RBCR1: u16 = NE2000_IO_BASE + 0x0b;
const NE2000_RCR: u16 = NE2000_IO_BASE + 0x0c;
const NE2000_TCR: u16 = NE2000_IO_BASE + 0x0d;
const NE2000_DCR: u16 = NE2000_IO_BASE + 0x0e;
const NE2000_IMR: u16 = NE2000_IO_BASE + 0x0f;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum PacketOwner {
    Free,
    Driver,
    Stack,
}

#[derive(Clone, Copy)]
pub struct PacketBuffer {
    pub bytes: [u8; MAX_FRAME],
    pub len: usize,
    pub owner: PacketOwner,
}

impl PacketBuffer {
    pub const fn empty() -> Self {
        Self {
            bytes: [0; MAX_FRAME],
            len: 0,
            owner: PacketOwner::Free,
        }
    }
}

trait FrameDevice {
    fn init(&mut self) -> bool;
    fn mac(&self) -> [u8; 6];
    fn transmit(&mut self, frame: &[u8]) -> bool;
    fn receive(&mut self, packet: &mut PacketBuffer) -> bool;
}

// The freestanding driver owns one inline device. Boxing would require
// allocator availability during early PCI initialization.
#[allow(clippy::large_enum_variant)]
pub enum NetworkDevice {
    Unavailable,
    Virtio(VirtioNet),
    Ne2000(Ne2000),
}

impl NetworkDevice {
    pub const fn new() -> Self {
        Self::Unavailable
    }

    pub fn discover(&mut self) -> bool {
        // Claim before any discovery/PIO/MMIO. Dropping a failed owner never
        // authorizes rediscovery or reuse of its possibly exposed DMA memory.
        let dma = VIRTIO_DMA
            .try_claim()
            .unwrap_or_else(|_| reject_device_init());
        let mut virtio = VirtioNet::new(dma);
        if virtio.init() {
            *self = Self::Virtio(virtio);
            return true;
        }
        // Failed negotiation may already have enabled queues or DRIVER_OK.
        // Do not lose the only device owner before observing reset; otherwise
        // a later power stop could mistake an active failed device for absent.
        let common = virtio.common;
        if common != 0 && !self.retire_failed_virtio(virtio, &mut PciCommonConfig(common)) {
            return false;
        }
        let mut ne2000 = Ne2000::new();
        if ne2000.init() {
            *self = Self::Ne2000(ne2000);
            return true;
        }
        false
    }

    fn retire_failed_virtio(
        &mut self,
        mut device: VirtioNet,
        config: &mut impl CommonConfig,
    ) -> bool {
        if device.stop_with(config, VIRTIO_RESET_POLL_LIMIT) {
            true
        } else {
            *self = Self::Virtio(device);
            false
        }
    }

    /// Reclaim all pinned pages only after an observed terminal reset.
    pub fn stop_for_power(&mut self) -> bool {
        match self {
            Self::Unavailable => true,
            Self::Virtio(device) => {
                if device.common == 0 {
                    device.ready = false;
                    return true;
                }
                device.stop_with(&mut PciCommonConfig(device.common), VIRTIO_RESET_POLL_LIMIT)
            }
            Self::Ne2000(_) => {
                ne2000_write(NE2000_IMR, 0);
                ne2000_write(NE2000_CR, 0x21);
                let stopped = (0..NE2000_POLL_LIMIT).any(|_| ne2000_read(NE2000_CR) & 3 == 1);
                *self = Self::Unavailable;
                stopped
            }
        }
    }

    /// Restart the admitted modern network device in its existing DMA owner.
    /// The finite budget and terminal reset timeout cannot be bypassed by retry.
    #[allow(dead_code)] // Owner interface exercised by the isolated VM profile.
    pub fn restart(&mut self) -> bool {
        match self {
            Self::Virtio(device) => device.restart(),
            _ => false,
        }
    }

    /// Logical removal keeps the stopped VirtIO owner and its permanent memory.
    /// Failed reset retains all DMA storage and denies subsequent restart.
    #[allow(dead_code)] // Owner interface exercised by the isolated VM profile.
    pub fn remove(&mut self) -> bool {
        match self {
            Self::Virtio(device) => {
                device.remove_with(&mut PciCommonConfig(device.common), VIRTIO_RESET_POLL_LIMIT)
            }
            _ => self.stop_for_power(),
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        match self {
            Self::Virtio(device) => device.mac(),
            Self::Ne2000(device) => device.mac(),
            Self::Unavailable => [0; 6],
        }
    }

    pub fn transmit(&mut self, frame: &[u8]) -> bool {
        match self {
            Self::Virtio(device) => device.transmit(frame),
            Self::Ne2000(device) => device.transmit(frame),
            Self::Unavailable => false,
        }
    }

    pub fn receive(&mut self, packet: &mut PacketBuffer) -> bool {
        match self {
            Self::Virtio(device) => device.receive(packet),
            Self::Ne2000(device) => device.receive(packet),
            Self::Unavailable => false,
        }
    }

    pub fn driver_name(&self) -> &'static str {
        match self {
            Self::Virtio(_) => "virtio-net-pci",
            Self::Ne2000(_) => "ne2000-pio-legacy-fallback",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn transport_name(&self) -> &'static str {
        match self {
            Self::Virtio(_) => "modern-pci",
            Self::Ne2000(_) => "legacy-pio",
            Self::Unavailable => "none",
        }
    }

    pub fn receive_buffer_count(&self) -> usize {
        match self {
            Self::Virtio(_) => VIRTQUEUE_SIZE,
            Self::Ne2000(_) => 1,
            Self::Unavailable => 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VirtqDescriptor {
    address: u64,
    length: u32,
    flags: u16,
    next: u16,
}

impl VirtqDescriptor {
    const fn empty() -> Self {
        Self {
            address: 0,
            length: 0,
            flags: 0,
            next: 0,
        }
    }

    // Fixed backing extents and directions for this non-chained profile.
    fn receive(address: u64) -> Self {
        Self {
            address,
            length: VIRTIO_BUFFER_BYTES as u32,
            flags: VIRTQ_DESC_F_WRITE,
            next: 0,
        }
    }

    fn transmit(address: u64, length: usize) -> Option<Self> {
        if !(VIRTIO_NET_HEADER_BYTES..=VIRTIO_BUFFER_BYTES).contains(&length) {
            return None;
        }
        Some(Self {
            address,
            length: length as u32,
            flags: 0,
            next: 0,
        })
    }
}

#[repr(C)]
struct VirtqAvailable {
    flags: u16,
    index: u16,
    ring: [u16; VIRTQUEUE_SIZE],
    used_event: u16,
}

impl VirtqAvailable {
    const fn empty() -> Self {
        Self {
            flags: 0,
            index: 0,
            ring: [0; VIRTQUEUE_SIZE],
            used_event: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VirtqUsedElement {
    id: u32,
    length: u32,
}

impl VirtqUsedElement {
    const fn empty() -> Self {
        Self { id: 0, length: 0 }
    }
}

#[repr(C, align(4))]
struct VirtqUsed {
    flags: u16,
    index: u16,
    ring: [VirtqUsedElement; VIRTQUEUE_SIZE],
    available_event: u16,
}

impl VirtqUsed {
    const fn empty() -> Self {
        Self {
            flags: 0,
            index: 0,
            ring: [VirtqUsedElement::empty(); VIRTQUEUE_SIZE],
            available_event: 0,
        }
    }
}

#[repr(C, align(4096))]
struct VirtqueueMemory {
    descriptors: [VirtqDescriptor; VIRTQUEUE_SIZE],
    available: VirtqAvailable,
    used: VirtqUsed,
    // CPU-only ownership metadata in this page's padding, outside every
    // advertised descriptor/available/used extent. The device must not touch it.
    tx_allocation: Option<PinnedBuffer>,
}

impl VirtqueueMemory {
    const fn empty() -> Self {
        Self {
            descriptors: [VirtqDescriptor::empty(); VIRTQUEUE_SIZE],
            available: VirtqAvailable::empty(),
            used: VirtqUsed::empty(),
            tx_allocation: None,
        }
    }
}

#[cfg(test)]
#[repr(C, align(4096))]
struct VirtioRxBuffers([[u8; VIRTIO_BUFFER_BYTES]; VIRTQUEUE_SIZE]);

#[cfg(test)]
#[repr(C, align(4096))]
struct VirtioTxBuffer([u8; VIRTIO_BUFFER_BYTES], Option<QueuePin>);

const _: () = assert!(
    core::mem::size_of::<VirtqueueMemory>() == 4096
        && VIRTIO_BUFFER_BYTES * 2 == 4096
        && VIRTQUEUE_SIZE == 2 * (QUEUE_PAGES - 2)
);

struct VirtioDmaMemory {
    #[cfg(not(test))]
    queues: Option<QueuePin>,
    #[cfg(test)]
    rx_queue: VirtqueueMemory,
    #[cfg(test)]
    tx_queue: VirtqueueMemory,
    #[cfg(test)]
    rx_buffers: VirtioRxBuffers,
    #[cfg(test)]
    tx_buffer: VirtioTxBuffer,
}

impl VirtioDmaMemory {
    // SAFETY: caller holds the unique claim. Host fixtures use the spare
    // half of the legacy TX page, outside its advertised byte extent.
    unsafe fn pin_slot(storage: *mut Self) -> *mut Option<QueuePin> {
        #[cfg(test)]
        {
            addr_of_mut!((*storage).tx_buffer.1)
        }
        #[cfg(not(test))]
        {
            addr_of_mut!((*storage).queues)
        }
    }

    const fn new() -> Self {
        Self {
            #[cfg(not(test))]
            queues: None,
            #[cfg(test)]
            rx_queue: VirtqueueMemory::empty(),
            #[cfg(test)]
            tx_queue: VirtqueueMemory::empty(),
            #[cfg(test)]
            rx_buffers: VirtioRxBuffers([[0; VIRTIO_BUFFER_BYTES]; VIRTQUEUE_SIZE]),
            #[cfg(test)]
            tx_buffer: VirtioTxBuffer([0; VIRTIO_BUFFER_BYTES], None),
        }
    }
}

static VIRTIO_DMA: PermanentDma<VirtioDmaMemory> = PermanentDma::new(VirtioDmaMemory::new());

/// Permanent claim metadata plus all dynamically granted DMA pages.
#[cfg(any(feature = "performance-metrics", feature = "network-test-faults"))]
pub fn reserved_dma_bytes() -> usize {
    core::mem::size_of::<PermanentDma<VirtioDmaMemory>>() + (QUEUE_PAGES + 1) * 4096
}

fn reject_device_init() -> ! {
    arch::disable_interrupts();
    serial::println("NETWORK_DEVICE_INIT_REJECTED policy=halt");
    arch::halt_loop()
}

#[cfg(any(test, feature = "performance-metrics", feature = "network-test-faults"))]
static VIRTIO_RX_BATCH_HIGH_WATER: AtomicU64 = AtomicU64::new(0);
#[cfg(any(test, feature = "performance-metrics", feature = "network-test-faults"))]
static VIRTIO_TX_OUTSTANDING_HIGH_WATER: AtomicU64 = AtomicU64::new(0);

static VIRTIO_INTERRUPT_EPOCH: AtomicU64 = AtomicU64::new(0);
static VIRTIO_INTERRUPT_PENDING: AtomicBool = AtomicBool::new(false);
static VIRTIO_RX_INTERRUPT_COMPLETIONS: AtomicU64 = AtomicU64::new(0);
static VIRTIO_TX_INTERRUPT_COMPLETIONS: AtomicU64 = AtomicU64::new(0);
static VIRTIO_RECOVERY_POLLS: AtomicU64 = AtomicU64::new(0);
static VIRTIO_RECOVERY_COMPLETIONS: AtomicU64 = AtomicU64::new(0);
static VIRTIO_RX_FRAMES: AtomicU64 = AtomicU64::new(0);
static VIRTIO_TX_FRAMES: AtomicU64 = AtomicU64::new(0);
static VIRTIO_QUEUE_NOTIFICATIONS: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "network-test-faults")]
#[derive(Clone, Copy, Default)]
pub struct NetworkDeviceMetrics {
    pub interrupts: u64,
    pub rx_interrupt_completions: u64,
    pub tx_interrupt_completions: u64,
    pub recovery_polls: u64,
    pub recovery_completions: u64,
    pub rx_frames: u64,
    pub tx_frames: u64,
    pub queue_notifications: u64,
}

/// Observed admitted RX completed batch and published single-owner TX depth.
#[cfg(any(test, feature = "performance-metrics", feature = "network-test-faults"))]
pub fn queue_high_water() -> (u64, u64) {
    (
        VIRTIO_RX_BATCH_HIGH_WATER.load(Ordering::Relaxed),
        VIRTIO_TX_OUTSTANDING_HIGH_WATER.load(Ordering::Relaxed),
    )
}

/// Called by the dedicated MSI-X interrupt stub. The handler deliberately
/// records readiness only; queue ownership is reclaimed by the normal network
/// coordinator, outside interrupt context.
pub fn record_virtio_interrupt() {
    VIRTIO_INTERRUPT_EPOCH.fetch_add(1, Ordering::Release);
    VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
}

#[cfg(feature = "network-test-faults")]
pub fn metrics() -> NetworkDeviceMetrics {
    NetworkDeviceMetrics {
        interrupts: VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire),
        rx_interrupt_completions: VIRTIO_RX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed),
        tx_interrupt_completions: VIRTIO_TX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed),
        recovery_polls: VIRTIO_RECOVERY_POLLS.load(Ordering::Relaxed),
        recovery_completions: VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed),
        rx_frames: VIRTIO_RX_FRAMES.load(Ordering::Relaxed),
        tx_frames: VIRTIO_TX_FRAMES.load(Ordering::Relaxed),
        queue_notifications: VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
    }
}

/// Isolated validation image only: the caller runs this before the global
/// network coordinator and halts afterwards. Logical removal retains the sole
/// stopped owner; it does not implement physical PCI hot-unplug.
#[cfg(feature = "hvm-test")]
pub fn hvm_lifecycle_probe() -> bool {
    #[cfg(not(test))]
    let baseline = crate::memory::allocated_frames();
    let mut network = NetworkDevice::new();
    if !network.discover() {
        return false;
    }
    if !matches!(network, NetworkDevice::Virtio(_)) || !hvm_packet_roundtrip(&mut network) {
        return false;
    }
    #[cfg(not(test))]
    if crate::memory::allocated_frames() != baseline + 7 {
        return false;
    }
    serial::println("HVM_LIFECYCLE_TX_FIRST_OK");
    serial::println("HVM_LIFECYCLE_RX_FIRST_OK");
    if !network.stop_for_power() {
        return false;
    }
    #[cfg(not(test))]
    if crate::memory::allocated_frames() != baseline {
        return false;
    }
    serial::println("HVM_LIFECYCLE_STOP_OK");
    if !network.restart() || !hvm_packet_roundtrip(&mut network) {
        return false;
    }
    #[cfg(not(test))]
    if crate::memory::allocated_frames() != baseline + 7 {
        return false;
    }
    serial::println("HVM_LIFECYCLE_RESTART_TX_OK");
    serial::println("HVM_LIFECYCLE_RESTART_RX_OK");
    if !network.remove() {
        return false;
    }
    let mut packet = PacketBuffer::empty();
    if network.restart() || network.transmit(&[0; 60]) || network.receive(&mut packet) {
        return false;
    }
    #[cfg(not(test))]
    if crate::memory::allocated_frames() != baseline {
        return false;
    }
    serial::println("HVM_LIFECYCLE_REMOVE_DENIAL_OK");
    true
}

#[cfg(feature = "hvm-test")]
fn hvm_packet_roundtrip(network: &mut NetworkDevice) -> bool {
    // Independent host response: an ARP request to the pinned user-network
    // gateway. Completion alone cannot satisfy reception after reconstruction.
    let mut frame = [0; 60];
    frame[..6].fill(0xff);
    frame[6..12].copy_from_slice(&network.mac());
    frame[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
    frame[22..28].copy_from_slice(&network.mac());
    frame[28..32].copy_from_slice(&[10, 0, 2, 15]);
    frame[38..42].copy_from_slice(&[10, 0, 2, 2]);
    if !network.transmit(&frame) {
        return false;
    }
    let mut packet = PacketBuffer::empty();
    for _ in 0..1_000_000 {
        if network.receive(&mut packet)
            && packet.len >= 42
            && packet.bytes[..6] == network.mac()
            && packet.bytes[12..22] == [8, 6, 0, 1, 8, 0, 6, 4, 0, 2]
            && packet.bytes[28..32] == [10, 0, 2, 2]
            && packet.bytes[38..42] == [10, 0, 2, 15]
        {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

#[derive(Clone, Copy)]
struct PciLocation {
    bus: u8,
    device: u8,
    function: u8,
}

#[derive(Clone, Copy)]
struct VirtioPciRegions {
    common: u64,
    notify: u64,
    notify_multiplier: u32,
    notify_length: u32,
    device: u64,
    msix: Option<MsixCapability>,
}

#[derive(Clone, Copy)]
struct MsixCapability {
    capability: u8,
    table: u64,
}

/// Retain only restart inputs, not duplicate common/MSI-X capability records.
/// The nonzero notify address gives Option an invalid-address niche.
#[derive(Clone, Copy)]
struct Admission {
    notify: core::num::NonZeroU64,
    device: u64,
    table: u64,
    multiplier: u32,
    length: u32,
    location: PciLocation,
    capability: u8,
}

impl Admission {
    fn new(location: PciLocation, regions: VirtioPciRegions, msix: MsixCapability) -> Option<Self> {
        Some(Self {
            notify: core::num::NonZeroU64::new(regions.notify)?,
            device: regions.device,
            table: msix.table,
            multiplier: regions.notify_multiplier,
            length: regions.notify_length,
            location,
            capability: msix.capability,
        })
    }
    fn regions(self, common: u64) -> (PciLocation, VirtioPciRegions, MsixCapability) {
        let msix = MsixCapability {
            capability: self.capability,
            table: self.table,
        };
        (
            self.location,
            VirtioPciRegions {
                common,
                notify: self.notify.get(),
                notify_multiplier: self.multiplier,
                notify_length: self.length,
                device: self.device,
                msix: Some(msix),
            },
            msix,
        )
    }
}

// Created only after modern PCI common-capability admission. The single driver
// owner serializes selector/register accesses; no IRQ handler accesses config.
struct PciCommonConfig(u64);

impl CommonConfig for PciCommonConfig {
    fn status(&mut self) -> u8 {
        // SAFETY: admitted common region contains this byte for the driver's lifetime.
        unsafe { mmio_read_u8(self.0, COMMON_DEVICE_STATUS) }
    }

    fn set_status(&mut self, value: u8) {
        // SAFETY: admitted common region and exclusive CPU config ownership, as above.
        unsafe { mmio_write_u8(self.0, COMMON_DEVICE_STATUS, value) }
    }

    fn device_features(&mut self) -> u64 {
        // SAFETY: aligned 32-bit fields in the admitted region. This sole owner
        // selects both banks; device values are validated by profile negotiation.
        unsafe {
            mmio_write_u32(self.0, COMMON_DEVICE_FEATURE_SELECT, 0);
            let low = mmio_read_u32(self.0, COMMON_DEVICE_FEATURE);
            mmio_write_u32(self.0, COMMON_DEVICE_FEATURE_SELECT, 1);
            u64::from(low) | (u64::from(mmio_read_u32(self.0, COMMON_DEVICE_FEATURE)) << 32)
        }
    }

    fn driver_features(&mut self) -> u64 {
        // SAFETY: same admitted aligned fields and serialized bank selection;
        // negotiation rejects any readback outside the exact selected profile.
        unsafe {
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE_SELECT, 0);
            let low = mmio_read_u32(self.0, COMMON_DRIVER_FEATURE);
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE_SELECT, 1);
            u64::from(low) | (u64::from(mmio_read_u32(self.0, COMMON_DRIVER_FEATURE)) << 32)
        }
    }

    fn set_driver_features(&mut self, value: u64) {
        // SAFETY: same exclusive region ownership. The profile writes only its
        // required, offered bits, before FEATURES_OK or queue publication.
        unsafe {
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE_SELECT, 0);
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE, value as u32);
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE_SELECT, 1);
            mmio_write_u32(self.0, COMMON_DRIVER_FEATURE, (value >> 32) as u32);
        }
    }
}

pub struct VirtioNet {
    frames: DriverFrames,
    dma: DmaClaim<VirtioDmaMemory>,
    init_started: bool,
    startup: virtio_profile::Startup,
    #[cfg(test)]
    tx_completion_on_notify: Option<(u16, VirtqUsedElement, bool)>,
    ready: bool,
    power_stop: Option<bool>,
    removed: bool,
    restarts_left: usize,
    admitted: Option<Admission>,
    common: u64,
    rx_notify: u64,
    tx_notify: u64,
    mac: [u8; 6],
    rx_available: u16,
    rx: RxBatch<VIRTQUEUE_SIZE>,
    rx_batch_interrupt: bool,
    tx: TxQueue,
    rx_idle_checks: usize,
}

impl VirtioNet {
    fn new(dma: DmaClaim<VirtioDmaMemory>) -> Self {
        Self {
            frames: DriverFrames::new(),
            dma,
            init_started: false,
            startup: virtio_profile::Startup::new(),
            #[cfg(test)]
            tx_completion_on_notify: None,
            ready: false,
            power_stop: None,
            removed: false,
            restarts_left: VIRTIO_RESTART_LIMIT,
            admitted: None,
            common: 0,
            rx_notify: 0,
            tx_notify: 0,
            mac: [0; 6],
            rx_available: 0,
            rx: RxBatch::new(0),
            rx_batch_interrupt: false,
            tx: TxQueue::new(),
            rx_idle_checks: 0,
        }
    }

    /// Reuse only this owner, and only after an observed terminal reset. A
    /// failed reset permanently denies further restart attempts, including a
    /// late zero status. Each restart constructs fresh queue grants.
    fn prepare_restart_with(&mut self, config: &mut impl CommonConfig, polls: usize) -> bool {
        if self.removed || self.restarts_left == 0 || self.admitted.is_none() {
            return false;
        }
        if !self.stop_with(config, polls) {
            return false;
        }
        self.restarts_left -= 1;
        self.startup = virtio_profile::Startup::new();
        self.power_stop = None;
        true
    }

    fn restart(&mut self) -> bool {
        let Some(admission) = self.admitted else {
            return false;
        };
        if !self.prepare_restart_with(&mut PciCommonConfig(self.common), VIRTIO_RESET_POLL_LIMIT) {
            return false;
        }
        let (location, regions, msix) = admission.regions(self.common);
        self.start_admitted(location, regions, msix)
    }

    fn remove_with(&mut self, config: &mut impl CommonConfig, polls: usize) -> bool {
        self.removed = true;
        self.stop_with(config, polls)
    }

    fn start_admitted(
        &mut self,
        location: PciLocation,
        regions: VirtioPciRegions,
        msix: MsixCapability,
    ) -> bool {
        if self.removed {
            return false;
        }
        // SAFETY: discovery supplies aligned MMIO regions on the trusted,
        // identity-mapped coherent x86 reference. This sole coordinator owns
        // the permanent DMA claim. No queue is cleared before reset completes;
        // any later failure retains all exposed memory without reclamation.
        unsafe {
            if self
                .startup
                .negotiate(&mut PciCommonConfig(self.common), VIRTIO_RESET_POLL_LIMIT)
                .is_err()
            {
                return self.fail();
            }

            let mut stable_config = false;
            for _ in 0..3 {
                let generation = mmio_read_u8(self.common, COMMON_CONFIG_GENERATION);
                for index in 0..self.mac.len() {
                    self.mac[index] = read_volatile((regions.device + index as u64) as *const u8);
                }
                if generation == mmio_read_u8(self.common, COMMON_CONFIG_GENERATION) {
                    stable_config = true;
                    break;
                }
            }
            if !stable_config || self.mac == [0; 6] || self.mac == [0xff; 6] {
                return self.fail();
            }
            serial::println("VIRTIO_NET_FEATURES_OK version=1 mac=true offloads=false");

            if !configure_msix(location, msix) {
                serial::println("VIRTIO_NET_MSIX_CONFIG_FAILED");
                return self.fail();
            }
            serial::println("VIRTIO_NET_MSIX_READY vector=48 queues=rx,tx");

            if !self.allocate_queues() {
                return self.fail();
            }
            serial::println("FRAME_DEVICE_PINNED device=virtio-rings-rx pages=6");
            let rx_queue = self.queue(false);
            let tx_queue = self.queue(true);
            let Some(rx_notify_offset) = self.configure_queue(VIRTIO_RX_QUEUE, rx_queue) else {
                return self.fail();
            };
            let Some(tx_notify_offset) = self.configure_queue(VIRTIO_TX_QUEUE, tx_queue) else {
                return self.fail();
            };
            let Some(rx_notify) = virtio_profile::notification_address(
                regions.notify,
                regions.notify_length,
                regions.notify_multiplier,
                rx_notify_offset,
            ) else {
                return self.fail();
            };
            let Some(tx_notify) = virtio_profile::notification_address(
                regions.notify,
                regions.notify_length,
                regions.notify_multiplier,
                tx_notify_offset,
            ) else {
                return self.fail();
            };
            self.rx_notify = rx_notify;
            self.tx_notify = tx_notify;

            if !self.allocate_tx_buffer() {
                return self.fail();
            }
            serial::println("FRAME_DEVICE_PINNED device=virtio-tx pages=1");
            self.prepare_receive_queue();
            self.tx = TxQueue::new();
            self.rx_idle_checks = 0;
            let status = virtio_profile::NEGOTIATED_STATUS | virtio_profile::DRIVER_OK;
            mmio_write_u8(self.common, COMMON_DEVICE_STATUS, status);
            if mmio_read_u8(self.common, COMMON_DEVICE_STATUS) != status {
                return self.fail();
            }
            self.ready = true;
            Self::notify(self.rx_notify, VIRTIO_RX_QUEUE);
            serial::println("VIRTIO_NET_QUEUES_READY rx=8 tx=8 layout=split");
        }
        true
    }

    fn allocate_queues(&mut self) -> bool {
        // SAFETY: the coordinator owns the permanent pin metadata. Fresh,
        // unpublished pages are aligned and initialized before MMIO exposure.
        unsafe {
            let storage = self.dma.as_mut_ptr();
            if (*VirtioDmaMemory::pin_slot(storage)).is_some() {
                return false;
            }
            let Some(pin) = self.frames.allocate_queues() else {
                return false;
            };
            (*VirtioDmaMemory::pin_slot(storage)) = Some(pin);
            for tx in [false, true] {
                write_volatile(self.queue(tx), VirtqueueMemory::empty());
            }
        }
        true
    }

    fn queue(&mut self, tx: bool) -> *mut VirtqueueMemory {
        // SAFETY: CPU-only metadata is exclusively claimed. No page borrow
        // escapes and only the owning coordinator can retire the returned ID.
        unsafe {
            let storage = self.dma.as_mut_ptr();
            if let Some(pin) = &(*VirtioDmaMemory::pin_slot(storage)) {
                return pin.address(usize::from(tx)) as *mut VirtqueueMemory;
            }
            #[cfg(test)]
            if tx {
                addr_of_mut!((*storage).tx_queue)
            } else {
                addr_of_mut!((*storage).rx_queue)
            }
            #[cfg(not(test))]
            reject_device_init()
        }
    }

    fn rx_address(&mut self, id: usize) -> u64 {
        assert!(id < VIRTQUEUE_SIZE);
        // SAFETY: only read claimed CPU metadata. The descriptor ID selects
        // one half of one pinned page, without any contiguity assumption.
        unsafe {
            let storage = self.dma.as_mut_ptr();
            if let Some(pin) = &(*VirtioDmaMemory::pin_slot(storage)) {
                return pin.address(2 + id / 2) + (id % 2 * VIRTIO_BUFFER_BYTES) as u64;
            }
            #[cfg(test)]
            {
                addr_of_mut!((*storage).rx_buffers.0[id]) as u64
            }
            #[cfg(not(test))]
            reject_device_init()
        }
    }

    fn stop_with(&mut self, config: &mut impl CommonConfig, polls: usize) -> bool {
        self.ready = false;
        if let Some(result) = self.power_stop {
            return result;
        }
        if self.startup.reset_failed() {
            self.power_stop = Some(false);
            return false;
        }
        config.set_status(0);
        let reset = (0..polls).any(|_| {
            let stopped = config.status() == 0;
            core::hint::spin_loop();
            stopped
        });
        // A terminal reset on the trusted modern VirtIO profile stops queue
        // access. No IOMMU/device translations are enabled on this profile.
        // Timeout retains the pin/page, including after a later zero status.
        if reset {
            fence(Ordering::Acquire);
            // SAFETY: the permanent CPU claim is live even before queue setup.
            let dynamic = unsafe { (*VirtioDmaMemory::pin_slot(self.dma.as_mut_ptr())).is_some() };
            #[cfg(not(test))]
            if !dynamic {
                self.power_stop = Some(true);
                return true;
            }
            // SAFETY: the sole claim owns the CPU-only tail field; no DMA
            // descriptor exposes it and no reference escapes this expression.
            let buffer = unsafe { (*self.queue(true)).tx_allocation.take() };
            if let Some(buffer) = buffer {
                // SAFETY: terminal reset retired hardware queue access; clear
                // the sole descriptor address before releasing its backing page.
                unsafe {
                    write_volatile(
                        addr_of_mut!((*self.queue(true)).descriptors[0]),
                        VirtqDescriptor::empty(),
                    );
                }
                // SAFETY: reset readback precedes this retirement; ready=false
                // excludes subsequent TX, and synchronous byte accesses ended.
                if !unsafe { buffer.release_after_reset(&mut self.frames) } {
                    reject_device_init();
                }
                serial::println("FRAME_DEVICE_RETIRED device=virtio-tx reset=true reclaimed=true");
            }
            if dynamic {
                // SAFETY: hardware has stopped and no further receive or
                // transmit can enter. Unlink every descriptor before dropping
                // the group pin, then scrub and free all six backing frames.
                unsafe {
                    for tx in [false, true] {
                        let queue = self.queue(tx);
                        for id in 0..VIRTQUEUE_SIZE {
                            write_volatile(
                                addr_of_mut!((*queue).descriptors[id]),
                                VirtqDescriptor::empty(),
                            );
                        }
                    }
                    let pin = (*VirtioDmaMemory::pin_slot(self.dma.as_mut_ptr()))
                        .take()
                        .unwrap();
                    self.frames.release_queues(pin);
                }
                serial::println(
                    "FRAME_DEVICE_RETIRED device=virtio-rings-rx reset=true reclaimed=true",
                );
            }
        }
        self.power_stop = Some(reset);
        reset
    }

    fn allocate_tx_buffer(&mut self) -> bool {
        if self.has_tx_buffer() {
            return false;
        }
        // SAFETY: only copy the peer identity from claimed CPU metadata.
        let peer = unsafe {
            (*VirtioDmaMemory::pin_slot(self.dma.as_mut_ptr()))
                .as_ref()
                .map(QueuePin::peer)
        };
        #[cfg(test)]
        let peer = peer.or_else(|| self.frames.new_peer());
        let Some(peer) = peer else {
            return false;
        };
        let buffer = PinnedBuffer::allocate(&mut self.frames, peer);
        let allocated = buffer.is_some();
        // SAFETY: exclusively claimed CPU-only field, outside all DMA extents;
        // initialization runs once before any TX publication.
        unsafe {
            (*self.queue(true)).tx_allocation = buffer;
        }
        allocated
    }

    fn has_tx_buffer(&mut self) -> bool {
        // SAFETY: only the sole coordinator accesses the CPU-only tail field;
        // the temporary borrow ends before any queue mutation or device access.
        unsafe { (*self.queue(true)).tx_allocation.is_some() }
    }

    fn tx_buffer_address(&mut self) -> u64 {
        // SAFETY: the sole claim protects this CPU-only field, outside device
        // extents. Copy only the address; no Rust page reference is created.
        if let Some(buffer) = unsafe { &(*self.queue(true)).tx_allocation } {
            return buffer.address();
        }
        // Old permanent-memory fixtures retain their original byte assertions.
        #[cfg(test)]
        {
            // SAFETY: host-only legacy fixture owns its permanent byte array.
            unsafe { addr_of_mut!((*self.dma.as_mut_ptr()).tx_buffer.0) as u64 }
        }
        #[cfg(not(test))]
        {
            reject_device_init()
        }
    }

    fn fail(&mut self) -> bool {
        self.ready = false;
        if self.common != 0 {
            // SAFETY: discovery retained this common MMIO region; the sole
            // coordinator owns config accesses. FAILED does not release DMA.
            let status = unsafe { mmio_read_u8(self.common, COMMON_DEVICE_STATUS) };
            // SAFETY: same region and serialized access; preserve status bits.
            unsafe {
                mmio_write_u8(
                    self.common,
                    COMMON_DEVICE_STATUS,
                    status | VIRTIO_STATUS_FAILED,
                )
            };
        }
        false
    }

    unsafe fn configure_queue(
        &self,
        queue_index: u16,
        memory: *mut VirtqueueMemory,
    ) -> Option<u16> {
        mmio_write_u16(self.common, COMMON_QUEUE_SELECT, queue_index);
        let offered_size = mmio_read_u16(self.common, COMMON_QUEUE_SIZE);
        if offered_size < VIRTQUEUE_SIZE as u16
            || mmio_read_u16(self.common, COMMON_QUEUE_ENABLE) != 0
        {
            return None;
        }
        mmio_write_u16(self.common, COMMON_QUEUE_SIZE, VIRTQUEUE_SIZE as u16);
        mmio_write_u16(self.common, COMMON_QUEUE_MSIX_VECTOR, 0);
        if mmio_read_u16(self.common, COMMON_QUEUE_MSIX_VECTOR) != 0 {
            return None;
        }
        mmio_write_u64(
            self.common,
            COMMON_QUEUE_DESC,
            addr_of_mut!((*memory).descriptors) as u64,
        );
        mmio_write_u64(
            self.common,
            COMMON_QUEUE_DRIVER,
            addr_of_mut!((*memory).available) as u64,
        );
        mmio_write_u64(
            self.common,
            COMMON_QUEUE_DEVICE,
            addr_of_mut!((*memory).used) as u64,
        );
        let notify_offset = mmio_read_u16(self.common, COMMON_QUEUE_NOTIFY_OFF);
        fence(Ordering::SeqCst);
        mmio_write_u16(self.common, COMMON_QUEUE_ENABLE, 1);
        Some(notify_offset)
    }

    unsafe fn prepare_receive_queue(&mut self) {
        let queue = self.queue(false);
        for index in 0..VIRTQUEUE_SIZE {
            write_volatile(
                addr_of_mut!((*queue).descriptors[index]),
                VirtqDescriptor::receive(self.rx_address(index)),
            );
            write_volatile(addr_of_mut!((*queue).available.ring[index]), index as u16);
        }
        fence(Ordering::Release);
        write_volatile(
            addr_of_mut!((*queue).available.index),
            VIRTQUEUE_SIZE as u16,
        );
        self.rx_available = VIRTQUEUE_SIZE as u16;
        self.rx = RxBatch::new(0);
        self.rx_batch_interrupt = false;
    }

    unsafe fn notify(address: u64, queue_index: u16) {
        fence(Ordering::SeqCst);
        write_volatile(address as *mut u16, queue_index);
        VIRTIO_QUEUE_NOTIFICATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

impl FrameDevice for VirtioNet {
    fn init(&mut self) -> bool {
        if self.init_started {
            reject_device_init();
        }
        self.init_started = true;
        let Some(location) = discover_virtio_net() else {
            return false;
        };
        let Some(regions) = discover_virtio_regions(location) else {
            return false;
        };
        let Some(msix) = regions.msix else {
            serial::println("VIRTIO_NET_MSIX_UNAVAILABLE");
            return false;
        };
        self.common = regions.common;

        self.admitted = Admission::new(location, regions, msix);
        self.start_admitted(location, regions, msix)
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        if !self.ready
            || self.rx.is_quarantined()
            || self.tx.is_quarantined()
            || frame.len() > MAX_FRAME
        {
            return false;
        }
        let wire_length = frame.len().max(60);
        let total_length = VIRTIO_NET_HEADER_BYTES + wire_length;
        if total_length > VIRTIO_BUFFER_BYTES {
            return false;
        }
        // An idle queue cannot have unconsumed completions. Check before
        // reserving/writing, so an unsolicited old completion cannot retire a
        // new publication and permit CPU reuse of a device-owned buffer.
        // SAFETY: sole CPU owner, pinned queue; this reads only device state.
        let used = unsafe { read_volatile(addr_of!((*self.queue(true)).used.index)) };
        fence(Ordering::Acquire);
        if used != self.tx.used_index() {
            self.tx.quarantine();
            serial::println("VIRTIO_NET_TX_UNSOLICITED_COMPLETION queue=quarantined");
            return false;
        }
        // Reserve before the first buffer/descriptor write. Neither a timeout
        // nor a malformed completion can authorize another publication.
        let Ok(publication) = self.tx.begin() else {
            return false;
        };
        // SAFETY: the coordinator serializes CPU access to queues and the pinned
        // TX page. The lifetime pin blocks free; TxQueue separately grants
        // CPU writes until release publication; completion is read only after
        // the used-index acquire. Invalid/unknown outcomes retain the allocation
        // and quarantine both data paths before any subsequent buffer mutation.
        unsafe {
            let queue = self.queue(true);
            let mut observed_interrupt = VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire);
            let buffer = self.tx_buffer_address() as *mut u8;
            core::ptr::write_bytes(buffer, 0, total_length);
            core::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                buffer.add(VIRTIO_NET_HEADER_BYTES),
                frame.len(),
            );
            write_volatile(
                addr_of_mut!((*queue).descriptors[0]),
                VirtqDescriptor::transmit(buffer as u64, total_length).unwrap(),
            );
            write_volatile(
                addr_of_mut!((*queue).available.ring[publication.ring_slot]),
                0,
            );
            fence(Ordering::Release);
            write_volatile(
                addr_of_mut!((*queue).available.index),
                publication.available_index,
            );
            Self::notify(self.tx_notify, VIRTIO_TX_QUEUE);
            #[cfg(any(test, feature = "performance-metrics", feature = "network-test-faults"))]
            VIRTIO_TX_OUTSTANDING_HIGH_WATER.fetch_max(1, Ordering::Relaxed);
            // Single-threaded host fixture injects device state only AFTER the
            // actual publication. No volatile host-memory data race is needed.
            #[cfg(test)]
            if let Some((used, element, interrupt)) = self.tx_completion_on_notify.take() {
                write_volatile(
                    addr_of_mut!(
                        (*queue).used.ring[self.tx.used_index() as usize % VIRTQUEUE_SIZE]
                    ),
                    element,
                );
                write_volatile(addr_of_mut!((*queue).used.index), used);
                if interrupt {
                    record_virtio_interrupt();
                }
            }
            for spin in 0..VIRTIO_POLL_LIMIT {
                let interrupt = VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire);
                let interrupt_driven = interrupt != observed_interrupt;
                let recovery = spin != 0 && spin % VIRTIO_RECOVERY_POLL_INTERVAL == 0;
                if !interrupt_driven && !recovery {
                    core::hint::spin_loop();
                    continue;
                }
                if interrupt_driven {
                    observed_interrupt = interrupt;
                } else {
                    VIRTIO_RECOVERY_POLLS.fetch_add(1, Ordering::Relaxed);
                }
                let used = read_volatile(addr_of!((*queue).used.index));
                // Order completion records and later CPU reuse AFTER observing
                // the device's completion publication, just as on RX.
                fence(Ordering::Acquire);
                if used != self.tx.used_index() {
                    let element = read_volatile(addr_of!(
                        (*queue).used.ring[self.tx.used_index() as usize % VIRTQUEUE_SIZE]
                    ));
                    if self.tx.complete(used, element.id).is_err() {
                        serial::println("VIRTIO_NET_TX_INVALID_COMPLETION queue=quarantined");
                        return false;
                    }
                    if interrupt_driven {
                        VIRTIO_TX_INTERRUPT_COMPLETIONS.fetch_add(1, Ordering::Relaxed);
                    } else {
                        VIRTIO_RECOVERY_COMPLETIONS.fetch_add(1, Ordering::Relaxed);
                    }
                    VIRTIO_TX_FRAMES.fetch_add(1, Ordering::Relaxed);
                    return true;
                }
            }
        }
        self.tx.quarantine();
        serial::println("VIRTIO_NET_TX_TIMEOUT queue=quarantined");
        false
    }

    fn receive(&mut self, packet: &mut PacketBuffer) -> bool {
        if !self.ready || self.rx.is_quarantined() || self.tx.is_quarantined() {
            return false;
        }
        // SAFETY: exclusive CPU claim and pinned coherent backing. The used
        // index is acquired before inspecting a bounded immutable completion
        // batch and exact writable descriptors. Copy precedes release repost;
        // any invalid admission returns without copying or relinquishing DMA.
        unsafe {
            let queue = self.queue(false);
            let pending = self.rx.pending();
            // Preserve new interrupt readiness while draining the admitted
            // snapshot. Replacing it could mix completions from before/after
            // a descriptor repost and hide duplicate IDs in the old batch.
            let notified = !pending && VIRTIO_INTERRUPT_PENDING.swap(false, Ordering::AcqRel);
            self.rx_idle_checks = self.rx_idle_checks.wrapping_add(1);
            let recovery = self
                .rx_idle_checks
                .is_multiple_of(VIRTIO_RECOVERY_POLL_INTERVAL);
            if !pending && !notified && !recovery {
                return false;
            }
            if !pending {
                if !notified {
                    VIRTIO_RECOVERY_POLLS.fetch_add(1, Ordering::Relaxed);
                }
                let used_index = read_volatile(addr_of!((*queue).used.index));
                fence(Ordering::Acquire);
                let count = usize::from(used_index.wrapping_sub(self.rx.used_index()));
                if count > VIRTQUEUE_SIZE {
                    self.rx.quarantine();
                    serial::println("VIRTIO_NET_RX_INVALID_USED_ADVANCE");
                    return self.fail();
                }
                let mut entries = [RxCompletion::EMPTY; VIRTQUEUE_SIZE];
                for (offset, entry) in entries[..count].iter_mut().enumerate() {
                    let slot =
                        self.rx.used_index().wrapping_add(offset as u16) as usize % VIRTQUEUE_SIZE;
                    let element = read_volatile(addr_of!((*queue).used.ring[slot]));
                    *entry = RxCompletion {
                        descriptor: element.id,
                        length: element.length,
                    };
                }
                // Validate every ID, duplicate and extent before the first
                // packet copy or descriptor return to the live device.
                if self.rx.admit(used_index, &entries[..count]).is_err() {
                    serial::println("VIRTIO_NET_RX_INVALID_COMPLETION queue=quarantined");
                    return self.fail();
                }
                for entry in &entries[..count] {
                    // Batch admission established this ID is in bounds. Never
                    // follow device-supplied addresses: require the exact fixed
                    // writable extent, with no chains/indirection, before copy
                    // or repost of even the first completed buffer.
                    let id = entry.descriptor as usize;
                    let descriptor = read_volatile(addr_of!((*queue).descriptors[id]));
                    if descriptor != VirtqDescriptor::receive(self.rx_address(id)) {
                        self.rx.quarantine();
                        serial::println("VIRTIO_NET_RX_INVALID_DESCRIPTOR queue=quarantined");
                        return self.fail();
                    }
                }
                #[cfg(any(
                    test,
                    feature = "performance-metrics",
                    feature = "network-test-faults"
                ))]
                VIRTIO_RX_BATCH_HIGH_WATER.fetch_max(count as u64, Ordering::Relaxed);
                self.rx_batch_interrupt = notified;
            }
            let Some(element) = self.rx.take() else {
                return false;
            };
            let descriptor = element.descriptor as usize;
            let frame_length = element.length as usize - VIRTIO_NET_HEADER_BYTES;
            let within_profile = frame_length <= MAX_FRAME;
            if within_profile {
                packet.owner = PacketOwner::Driver;
                core::ptr::copy_nonoverlapping(
                    (self.rx_address(descriptor) as *const u8).add(VIRTIO_NET_HEADER_BYTES),
                    packet.bytes.as_mut_ptr(),
                    frame_length,
                );
                packet.len = frame_length;
                packet.owner = PacketOwner::Stack;
                if self.rx_batch_interrupt {
                    VIRTIO_RX_INTERRUPT_COMPLETIONS.fetch_add(1, Ordering::Relaxed);
                } else {
                    VIRTIO_RECOVERY_COMPLETIONS.fetch_add(1, Ordering::Relaxed);
                }
                VIRTIO_RX_FRAMES.fetch_add(1, Ordering::Relaxed);
            } else {
                // Ownership is valid, but this frame exceeds the stack's
                // unchanged packet budget. Drop and repost without a copy.
                serial::println("VIRTIO_NET_RX_INVALID_BUFFER");
            }
            write_volatile(
                addr_of_mut!((*queue).available.ring[self.rx_available as usize % VIRTQUEUE_SIZE]),
                descriptor as u16,
            );
            fence(Ordering::Release);
            self.rx_available = self.rx_available.wrapping_add(1);
            write_volatile(addr_of_mut!((*queue).available.index), self.rx_available);
            Self::notify(self.rx_notify, VIRTIO_RX_QUEUE);
            within_profile
        }
    }
}

fn discover_virtio_net() -> Option<PciLocation> {
    for bus in 0u16..=255 {
        for device in 0u8..32 {
            for function in 0u8..8 {
                let location = PciLocation {
                    bus: bus as u8,
                    device,
                    function,
                };
                let id = pci_read_u32(location, 0);
                if id as u16 != PCI_VENDOR_VIRTIO {
                    continue;
                }
                let device_id = (id >> 16) as u16;
                if device_id != virtio_profile::NET_PCI_DEVICE_ID {
                    continue;
                }
                if pci_read_u8(location, 0x0b) != 0x02 {
                    continue;
                }
                return Some(location);
            }
        }
    }
    None
}

fn discover_virtio_regions(location: PciLocation) -> Option<VirtioPciRegions> {
    let regions = crate::virtio_bus::admit(
        crate::virtio_bus::Location {
            bus: location.bus,
            device: location.device,
            function: location.function,
        },
        virtio_profile::NET_PCI_DEVICE_ID,
        6,
    )?;
    Some(VirtioPciRegions {
        common: regions.common.base,
        notify: regions.notify.base,
        notify_length: regions.notify.length,
        notify_multiplier: regions.notify_multiplier,
        device: regions.device?.base,
        msix: regions.msix.map(|m| MsixCapability {
            capability: m.capability,
            table: m.table.base,
        }),
    })
}

unsafe fn configure_msix(location: PciLocation, msix: MsixCapability) -> bool {
    // Mask the function while the table entry is being programmed. Entry 0 is
    // shared by the RX and TX queues; the coordinator determines which used
    // ring actually advanced before reclaiming any descriptor.
    let control = pci_read_u16(location, msix.capability.wrapping_add(2));
    pci_write_u16(
        location,
        msix.capability.wrapping_add(2),
        control | (1 << 14),
    );
    write_volatile((msix.table + 12) as *mut u32, 1);
    write_volatile(msix.table as *mut u32, X86_MSI_ADDRESS);
    write_volatile((msix.table + 4) as *mut u32, 0);
    write_volatile((msix.table + 8) as *mut u32, VIRTIO_MSIX_VECTOR as u32);
    fence(Ordering::SeqCst);
    write_volatile((msix.table + 12) as *mut u32, 0);
    pci_write_u16(
        location,
        msix.capability.wrapping_add(2),
        (control | (1 << 15)) & !(1 << 14),
    );
    pci_read_u16(location, msix.capability.wrapping_add(2)) & (1 << 15) != 0
}

fn pci_read_u8(location: PciLocation, offset: u8) -> u8 {
    (pci_read_u32(location, offset) >> (u32::from(offset & 3) * 8)) as u8
}

fn pci_read_u16(location: PciLocation, offset: u8) -> u16 {
    (pci_read_u32(location, offset) >> (u32::from(offset & 2) * 8)) as u16
}

fn pci_read_u32(location: PciLocation, offset: u8) -> u32 {
    let address = 0x8000_0000u32
        | u32::from(location.bus) << 16
        | u32::from(location.device) << 11
        | u32::from(location.function) << 8
        | u32::from(offset & 0xfc);
    unsafe {
        arch::outl(PCI_CONFIG_ADDRESS, address);
        arch::inl(PCI_CONFIG_DATA)
    }
}

fn pci_write_u32(location: PciLocation, offset: u8, value: u32) {
    let address = 0x8000_0000u32
        | u32::from(location.bus) << 16
        | u32::from(location.device) << 11
        | u32::from(location.function) << 8
        | u32::from(offset & 0xfc);
    unsafe {
        arch::outl(PCI_CONFIG_ADDRESS, address);
        arch::outl(PCI_CONFIG_DATA, value);
    }
}

fn pci_write_u16(location: PciLocation, offset: u8, value: u16) {
    let shift = u32::from(offset & 2) * 8;
    let mask = !(0xffffu32 << shift);
    let current = pci_read_u32(location, offset);
    pci_write_u32(
        location,
        offset,
        (current & mask) | (u32::from(value) << shift),
    );
}

unsafe fn mmio_read_u8(base: u64, offset: usize) -> u8 {
    read_volatile((base + offset as u64) as *const u8)
}

unsafe fn mmio_read_u16(base: u64, offset: usize) -> u16 {
    read_volatile((base + offset as u64) as *const u16)
}

unsafe fn mmio_read_u32(base: u64, offset: usize) -> u32 {
    read_volatile((base + offset as u64) as *const u32)
}

unsafe fn mmio_write_u8(base: u64, offset: usize, value: u8) {
    write_volatile((base + offset as u64) as *mut u8, value);
}

unsafe fn mmio_write_u16(base: u64, offset: usize, value: u16) {
    write_volatile((base + offset as u64) as *mut u16, value);
}

unsafe fn mmio_write_u32(base: u64, offset: usize, value: u32) {
    write_volatile((base + offset as u64) as *mut u32, value);
}

unsafe fn mmio_write_u64(base: u64, offset: usize, value: u64) {
    write_volatile((base + offset as u64) as *mut u64, value);
}

pub struct Ne2000 {
    mac: [u8; 6],
    next_rx: u8,
}

impl Ne2000 {
    const fn new() -> Self {
        Self {
            mac: [0; 6],
            next_rx: NE2000_RX_START + 1,
        }
    }

    fn ring_read(&mut self, address: u16, output: &mut [u8]) -> bool {
        let ring_end = u16::from(NE2000_RX_STOP) << 8;
        if address + output.len() as u16 <= ring_end {
            return self.remote_read(address, output);
        }
        let first = usize::from(ring_end - address);
        self.remote_read(address, &mut output[..first])
            && self.remote_read(u16::from(NE2000_RX_START) << 8, &mut output[first..])
    }

    fn remote_read(&mut self, address: u16, output: &mut [u8]) -> bool {
        let count = (output.len() + 1) & !1;
        ne2000_write(NE2000_CR, 0x22);
        ne2000_write(NE2000_RBCR0, count as u8);
        ne2000_write(NE2000_RBCR1, (count >> 8) as u8);
        ne2000_write(NE2000_RSAR0, address as u8);
        ne2000_write(NE2000_RSAR1, (address >> 8) as u8);
        ne2000_write(NE2000_ISR, 0x40);
        ne2000_write(NE2000_CR, 0x0a);
        for index in (0..count).step_by(2) {
            let word = unsafe { arch::inw(NE2000_DATA_PORT) }.to_le_bytes();
            if index < output.len() {
                output[index] = word[0];
            }
            if index + 1 < output.len() {
                output[index + 1] = word[1];
            }
        }
        ne2000_wait_register(NE2000_ISR, 0x40)
    }

    fn remote_write(&mut self, address: u16, input: &[u8]) -> bool {
        let count = (input.len() + 1) & !1;
        ne2000_write(NE2000_CR, 0x22);
        ne2000_write(NE2000_RBCR0, count as u8);
        ne2000_write(NE2000_RBCR1, (count >> 8) as u8);
        ne2000_write(NE2000_RSAR0, address as u8);
        ne2000_write(NE2000_RSAR1, (address >> 8) as u8);
        ne2000_write(NE2000_ISR, 0x40);
        ne2000_write(NE2000_CR, 0x12);
        for index in (0..count).step_by(2) {
            let low = input.get(index).copied().unwrap_or(0);
            let high = input.get(index + 1).copied().unwrap_or(0);
            unsafe { arch::outw(NE2000_DATA_PORT, u16::from_le_bytes([low, high])) };
        }
        ne2000_wait_register(NE2000_ISR, 0x40)
    }

    fn reset_ring(&mut self, current: u8) {
        self.next_rx = if (NE2000_RX_START..NE2000_RX_STOP).contains(&current) {
            current
        } else {
            NE2000_RX_START + 1
        };
        let boundary = if self.next_rx == NE2000_RX_START {
            NE2000_RX_STOP - 1
        } else {
            self.next_rx - 1
        };
        ne2000_write(NE2000_BNRY, boundary);
    }
}

impl FrameDevice for Ne2000 {
    fn init(&mut self) -> bool {
        let reset = unsafe { arch::inb(NE2000_RESET_PORT) };
        if reset == 0xff {
            return false;
        }
        unsafe { arch::outb(NE2000_RESET_PORT, reset) };
        if !ne2000_wait_register(NE2000_ISR, 0x80) {
            return false;
        }
        ne2000_write(NE2000_CR, 0x21);
        ne2000_write(NE2000_DCR, 0x49);
        ne2000_write(NE2000_RBCR0, 0);
        ne2000_write(NE2000_RBCR1, 0);
        ne2000_write(NE2000_RCR, 0x20);
        ne2000_write(NE2000_TCR, 0x02);
        ne2000_write(NE2000_PSTART, NE2000_RX_START);
        ne2000_write(NE2000_BNRY, NE2000_RX_START);
        ne2000_write(NE2000_PSTOP, NE2000_RX_STOP);
        ne2000_write(NE2000_ISR, 0xff);
        ne2000_write(NE2000_IMR, 0);
        let mut prom = [0u8; 32];
        if !self.remote_read(0, &mut prom) {
            return false;
        }
        for (index, byte) in self.mac.iter_mut().enumerate() {
            *byte = prom[index * 2];
        }
        if self.mac == [0; 6] || self.mac == [0xff; 6] {
            return false;
        }
        ne2000_write(NE2000_CR, 0x61);
        for (index, byte) in self.mac.iter().copied().enumerate() {
            ne2000_write(NE2000_IO_BASE + 1 + index as u16, byte);
        }
        ne2000_write(NE2000_IO_BASE + 7, self.next_rx);
        for offset in 8..=15 {
            ne2000_write(NE2000_IO_BASE + offset, 0);
        }
        ne2000_write(NE2000_CR, 0x22);
        ne2000_write(NE2000_TCR, 0);
        ne2000_write(NE2000_RCR, 0x04);
        ne2000_write(NE2000_ISR, 0xff);
        true
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        if frame.len() > MAX_FRAME {
            return false;
        }
        let wire_len = frame.len().max(60);
        let mut padded = [0u8; MAX_FRAME];
        padded[..frame.len()].copy_from_slice(frame);
        if !self.remote_write(u16::from(NE2000_TX_PAGE) << 8, &padded[..wire_len]) {
            return false;
        }
        ne2000_write(NE2000_TPSR, NE2000_TX_PAGE);
        ne2000_write(NE2000_TBCR0, wire_len as u8);
        ne2000_write(NE2000_TBCR1, (wire_len >> 8) as u8);
        ne2000_write(NE2000_ISR, 0x0a);
        ne2000_write(NE2000_CR, 0x26);
        for _ in 0..NE2000_POLL_LIMIT {
            let status = ne2000_read(NE2000_ISR);
            if status & 0x02 != 0 {
                ne2000_write(NE2000_ISR, 0x02);
                return true;
            }
            if status & 0x08 != 0 {
                ne2000_write(NE2000_ISR, 0x08);
                return false;
            }
        }
        false
    }

    fn receive(&mut self, packet: &mut PacketBuffer) -> bool {
        ne2000_write(NE2000_CR, 0x62);
        let current = ne2000_read(NE2000_IO_BASE + 7);
        ne2000_write(NE2000_CR, 0x22);
        if self.next_rx == current {
            return false;
        }
        let mut header = [0u8; 4];
        if !self.ring_read(u16::from(self.next_rx) << 8, &mut header) {
            return false;
        }
        let next = header[1];
        let recorded = usize::from(u16::from_le_bytes([header[2], header[3]]));
        if header[0] & 0x01 == 0
            || !(NE2000_RX_START..NE2000_RX_STOP).contains(&next)
            || !(4..=MAX_FRAME + 4).contains(&recorded)
        {
            self.reset_ring(current);
            return false;
        }
        let len = recorded - 4;
        packet.owner = PacketOwner::Driver;
        if !self.ring_read((u16::from(self.next_rx) << 8) + 4, &mut packet.bytes[..len]) {
            packet.owner = PacketOwner::Free;
            return false;
        }
        packet.len = len;
        packet.owner = PacketOwner::Stack;
        self.next_rx = next;
        let boundary = if next == NE2000_RX_START {
            NE2000_RX_STOP - 1
        } else {
            next - 1
        };
        ne2000_write(NE2000_BNRY, boundary);
        true
    }
}

fn ne2000_write(port: u16, value: u8) {
    unsafe { arch::outb(port, value) };
}

fn ne2000_read(port: u16) -> u8 {
    unsafe { arch::inb(port) }
}

fn ne2000_wait_register(port: u16, mask: u8) -> bool {
    for _ in 0..NE2000_POLL_LIMIT {
        if ne2000_read(port) & mask != 0 {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "device_reset_schedule_tests.rs"]
mod reset_schedule_tests;

#[cfg(test)]
mod completion_tests {
    use super::*;
    // Successful TX fixtures share the production global diagnostic counters.
    static COMPLETION_FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // Native-only fixture: each device gets independent, intentionally leaked
    // storage matching the production static lifetime. No hardware DMA runs.
    fn host_device() -> VirtioNet {
        let storage = std::boxed::Box::leak(std::boxed::Box::new(PermanentDma::new(
            VirtioDmaMemory::new(),
        )));
        let mut device = VirtioNet::new(storage.try_claim().unwrap());
        device.ready = true; // Completion fixture starts after successful initialization.
        device
    }

    struct Config {
        reads: usize,
        writes: usize,
        delay: usize,
    }
    impl CommonConfig for Config {
        fn status(&mut self) -> u8 {
            self.reads += 1;
            if self.reads > self.delay {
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
            panic!("no negotiation")
        }
        fn driver_features(&mut self) -> u64 {
            panic!("no negotiation")
        }
        fn set_driver_features(&mut self, _: u64) {
            panic!("no negotiation")
        }
    }

    fn admit_host_lifecycle(device: &mut VirtioNet) {
        device.admitted = Admission::new(
            PciLocation {
                bus: 0,
                device: 1,
                function: 0,
            },
            VirtioPciRegions {
                common: 0,
                notify: 0x1000,
                notify_multiplier: 0,
                notify_length: 2,
                device: 0,
                msix: None,
            },
            MsixCapability {
                capability: 0x40,
                table: 0,
            },
        );
    }

    #[test]
    fn lifecycle_restart_budget_and_removal_preserve_the_same_dma_owner() {
        let mut device = host_device();
        admit_host_lifecycle(&mut device);
        let memory = device.dma.as_mut_ptr();
        let mut config = Config {
            reads: 0,
            writes: 0,
            delay: 0,
        };
        for remaining in (0..VIRTIO_RESTART_LIMIT).rev() {
            assert!(device.allocate_tx_buffer());
            assert!(device.prepare_restart_with(&mut config, 1));
            assert_eq!(device.restarts_left, remaining);
            assert_eq!(device.dma.as_mut_ptr(), memory);
            assert!(!device.ready);
            assert!(!device.has_tx_buffer());
            assert!(!device.frames.allocated);
            assert_eq!(device.frames.bytes(), &[0; 4096]);
            assert_eq!(device.frames.frees, VIRTIO_RESTART_LIMIT - remaining);
        }
        let io = (config.reads, config.writes);
        assert!(!device.prepare_restart_with(&mut config, 1));
        assert_eq!((config.reads, config.writes), io);
        assert!(device.remove_with(&mut config, 1));
        let io = (config.reads, config.writes);
        assert!(device.remove_with(&mut config, 1));
        assert!(!device.prepare_restart_with(&mut config, 1));
        assert!(!device.transmit(&[0x61; 60]));
        assert_eq!((config.reads, config.writes), io);
    }

    #[test]
    fn lifecycle_timeout_late_zero_and_removed_owner_never_restart_or_release() {
        for removed in [false, true] {
            let mut device = host_device();
            admit_host_lifecycle(&mut device);
            assert!(device.allocate_tx_buffer());
            let mut config = Config {
                reads: 0,
                writes: 0,
                delay: usize::MAX,
            };
            if removed {
                assert!(!device.remove_with(&mut config, 2));
            } else {
                assert!(!device.prepare_restart_with(&mut config, 2));
            }
            let io = (config.reads, config.writes);
            config.delay = 0;
            for _ in 0..3 {
                assert!(!device.prepare_restart_with(&mut config, 8));
                assert!(!device.remove_with(&mut config, 8));
                assert!(device.has_tx_buffer());
                assert!(device.frames.allocated);
                assert_eq!(device.frames.frees, 0);
                assert!(!device.ready);
            }
            assert_eq!((config.reads, config.writes), io);
            assert_eq!(device.restarts_left, VIRTIO_RESTART_LIMIT);
        }
    }

    #[test]
    fn lifecycle_unadmitted_and_allocation_failure_publish_no_restart_authority() {
        let mut device = host_device();
        let mut config = Config {
            reads: 0,
            writes: 0,
            delay: 0,
        };
        assert!(!device.prepare_restart_with(&mut config, 1));
        assert_eq!((config.reads, config.writes), (0, 0));
        admit_host_lifecycle(&mut device);
        assert!(device.allocate_tx_buffer());
        assert!(device.prepare_restart_with(&mut config, 1));
        device.frames.deny_allocation = true;
        assert!(!device.allocate_tx_buffer());
        assert!(!device.ready);
        assert!(!device.has_tx_buffer());
        assert!(!device.frames.allocated);
        assert_eq!(device.frames.frees, 1);
        assert!(device.remove_with(&mut config, 1));
        assert!(!device.restart());
    }

    #[test]
    fn denied_startup_never_programs_msix_publishes_queues_or_allocates_tx() {
        let mut device = host_device();
        device.ready = false;
        let mut common = [0u64; 7];
        let mut table = [0x5555_5555u32; 4];
        device.common = common.as_mut_ptr() as u64;
        let location = PciLocation {
            bus: 0,
            device: 1,
            function: 0,
        };
        let msix = MsixCapability {
            capability: 0x40,
            table: table.as_mut_ptr() as u64,
        };
        let regions = VirtioPciRegions {
            common: device.common,
            notify: 0,
            notify_multiplier: 0,
            notify_length: 2,
            device: 0,
            msix: Some(msix),
        };
        // SAFETY: this host fixture exclusively owns its stationary permanent
        // DMA claim and initialized aligned RAM config. No hardware DMA or IRQ
        // runs; feature admission fails before device-config/MSI-X/queue access.
        unsafe {
            let memory = device.dma.as_mut_ptr();
            (*memory).rx_queue.available.index = 0x7142;
            (*memory).tx_queue.available.index = 0x8293;
            assert!(!device.start_admitted(location, regions, msix));
            assert_eq!((*memory).rx_queue.available.index, 0x7142);
            assert_eq!((*memory).tx_queue.available.index, 0x8293);
            assert!(!device.start_admitted(location, regions, msix));
            assert_eq!((*memory).rx_queue.available.index, 0x7142);
            assert_eq!((*memory).tx_queue.available.index, 0x8293);
        }
        assert_eq!(table, [0x5555_5555; 4]);
        assert!(!device.ready);
        assert!(!device.frames.allocated);
        assert_eq!(device.frames.frees, 0);
        assert!(!device.has_tx_buffer());
        assert_eq!(
            (common[2] >> 32) as u8 & VIRTIO_STATUS_FAILED,
            VIRTIO_STATUS_FAILED
        );
    }

    #[test]
    fn dynamic_queue_cutoffs_return_every_unpublished_page() {
        for cutoff in 0..=QUEUE_PAGES {
            let mut device = host_device();
            device.frames.cutoff = cutoff;
            device.frames.deny_pin = cutoff == QUEUE_PAGES;
            assert!(!device.allocate_queues());
            assert_eq!(device.frames.frees, cutoff);
            assert!(device.frames.scrubbed());
            device.frames.deny_pin = false;
            device.frames.cutoff = QUEUE_PAGES;
            assert!(device.allocate_queues());
            assert!(!device.allocate_queues());
            assert!(!device.allocate_tx_buffer());
            assert_eq!(device.frames.frees, cutoff);
            assert!(device.stop_with(
                &mut Config {
                    reads: 0,
                    writes: 0,
                    delay: 0
                },
                1
            ));
            assert_eq!(device.frames.frees, cutoff + QUEUE_PAGES);
            assert!(device.frames.scrubbed());
        }
    }

    #[test]
    fn dynamic_rx_all_descriptors_retire_together_only_on_reset() {
        let _fixture = COMPLETION_FIXTURE.lock().unwrap();
        for delay in 0..=4 {
            let mut device = host_device();
            admit_host_lifecycle(&mut device);
            let mut notify = 0u16;
            device.rx_notify = &mut notify as *mut u16 as u64;
            for cycle in 0..2 {
                assert!(device.allocate_queues());
                assert!(device.allocate_tx_buffer());
                device.ready = true;
                let mut packet = PacketBuffer::empty();
                // SAFETY: host-only aligned storage, no hardware walker or
                // concurrent device. Publish one complete eight-buffer batch.
                unsafe {
                    device.prepare_receive_queue();
                    let queue = device.queue(false);
                    for id in 0..VIRTQUEUE_SIZE {
                        let address = device.rx_address(id);
                        assert_eq!((*queue).descriptors[id], VirtqDescriptor::receive(address));
                        core::ptr::write_bytes(
                            address as *mut u8,
                            id as u8 + 1,
                            VIRTIO_BUFFER_BYTES,
                        );
                        (*queue).used.ring[id] = VirtqUsedElement {
                            id: id as u32,
                            length: VIRTIO_NET_HEADER_BYTES as u32 + 60,
                        };
                    }
                    (*queue).used.index = VIRTQUEUE_SIZE as u16;
                }
                record_virtio_interrupt();
                for id in 0..VIRTQUEUE_SIZE {
                    assert!(device.receive(&mut packet));
                    assert_eq!(&packet.bytes[..60], &[id as u8 + 1; 60]);
                }
                let mut config = Config {
                    reads: 0,
                    writes: 0,
                    delay,
                };
                let reset = delay < 4;
                assert_eq!(device.stop_with(&mut config, 4), reset);
                assert_eq!(device.frames.frees, (cycle + usize::from(reset)) * 7);
                config.delay = 0;
                assert_eq!(device.stop_with(&mut config, 4), reset);
                assert!(!device.receive(&mut packet));
                if !reset {
                    assert!(!device.prepare_restart_with(&mut config, 4));
                    // SAFETY: failed reset retains all fixture RAM and pins.
                    unsafe {
                        for id in 0..VIRTQUEUE_SIZE {
                            let address = device.rx_address(id);
                            assert_eq!((*device.queue(false)).descriptors[id].address, address);
                            assert_eq!(
                                core::slice::from_raw_parts(
                                    address as *const u8,
                                    VIRTIO_BUFFER_BYTES
                                ),
                                &[id as u8 + 1; VIRTIO_BUFFER_BYTES]
                            );
                        }
                    }
                    break;
                }
                assert!(device.frames.scrubbed());
                if cycle == 0 {
                    assert!(device.prepare_restart_with(&mut config, 4));
                }
            }
        }
    }

    #[test]
    fn dynamic_tx_page_retires_only_after_terminal_reset() {
        let _fixture = COMPLETION_FIXTURE.lock().unwrap();
        for (delay, polls, reset) in [(0, 1, true), (3, 4, true), (4, 4, false), (0, 0, false)] {
            let mut device = host_device();
            assert!(device.allocate_tx_buffer());
            assert!(!device.allocate_tx_buffer());
            let address = device.tx_buffer_address();
            let mut notify = 0u16;
            device.tx_notify = &mut notify as *mut u16 as u64;
            device.tx_completion_on_notify =
                Some((1, VirtqUsedElement { id: 0, length: 0 }, false));
            assert!(device.transmit(&[0x6d; 60]));
            assert!(device.frames.allocated);
            assert_eq!(device.frames.frees, 0); // Completion never frees storage.
            assert_eq!(
                &device.frames.bytes()[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60],
                &[0x6d; 60]
            );
            // A timed-out second TX quarantines the queue and retains the page.
            assert!(!device.transmit(&[0x71; 60]));
            assert!(device.tx.is_quarantined());
            let bytes = *device.frames.bytes();
            let mut config = Config {
                reads: 0,
                writes: 0,
                delay,
            };
            assert_eq!(device.stop_with(&mut config, polls), reset);
            assert_eq!(device.frames.allocated, !reset);
            assert_eq!(device.frames.frees, usize::from(reset));
            assert_eq!(
                device.frames.bytes(),
                if reset { &[0; 4096] } else { &bytes }
            );
            assert_eq!(!device.has_tx_buffer(), reset);
            // SAFETY: fixture owns the queue and has no actual device accesses.
            unsafe {
                let queue = addr_of_mut!((*device.dma.as_mut_ptr()).tx_queue);
                assert_eq!(
                    (*queue).descriptors[0].address,
                    if reset { 0 } else { address }
                );
                if !reset {
                    // A valid-looking completion after failed reset is too late.
                    (*queue).used.ring[1] = VirtqUsedElement { id: 0, length: 0 };
                    (*queue).used.index = 2;
                }
            }
            // Late completion/zero cannot re-arm the driver or reclaim a timeout.
            config.delay = 0;
            let reads = config.reads;
            for _ in 0..8 {
                assert_eq!(device.stop_with(&mut config, 8), reset);
                assert!(!device.transmit(&[0x99; 60]));
                assert_eq!(device.frames.frees, usize::from(reset));
            }
            assert_eq!(config.reads, reads);
            assert_eq!(config.writes, 1);
            if !reset {
                assert_eq!(device.tx_buffer_address(), address);
            }
        }
    }

    #[test]
    fn dynamic_tx_admission_failure_preserves_existing_dma() {
        for deny_pin in [false, true] {
            let mut device = host_device();
            device.frames.deny_pin = deny_pin;
            device.frames.deny_allocation = !deny_pin;
            // SAFETY: fixture owns this live pinned queue; no device runs.
            unsafe {
                (*device.dma.as_mut_ptr()).tx_queue.available.index = 73;
            }
            assert!(!device.allocate_tx_buffer());
            assert!(!device.has_tx_buffer());
            assert!(!device.frames.allocated);
            assert_eq!(device.frames.frees, usize::from(deny_pin));
            // SAFETY: same exclusive fixture ownership; admission touched no queue.
            assert_eq!(
                unsafe { (*device.dma.as_mut_ptr()).tx_queue.available.index },
                73
            );
        }
    }

    #[test]
    fn power_stop_observes_bounded_reset_and_never_reuses_dma() {
        for (delay, polls, expected, reads) in [
            (0, 0, false, 0),
            (0, 1, true, 1),
            (3, 4, true, 4),
            (4, 4, false, 4),
        ] {
            let storage = std::boxed::Box::leak(std::boxed::Box::new(PermanentDma::new(
                VirtioDmaMemory::new(),
            )));
            let mut config = Config {
                reads: 0,
                writes: 0,
                delay,
            };
            {
                let mut device = VirtioNet::new(storage.try_claim().unwrap());
                device.ready = true;
                // SAFETY: host-only exclusive permanent DMA fixture, no real device.
                unsafe {
                    let memory = device.dma.as_mut_ptr();
                    (*memory).tx_buffer.0.fill(0x55);
                    (*memory).rx_queue.available.index = 8;
                    assert_eq!(device.stop_with(&mut config, polls), expected);
                    assert_eq!(config.reads, reads);
                    config.delay = 0; // Late reset completion grants no second attempt.
                    for _ in 0..32 {
                        assert_eq!(device.stop_with(&mut config, 8), expected);
                        assert!(!device.ready);
                        assert!(!device.transmit(&[0x77; 60]));
                        assert!(!device.receive(&mut PacketBuffer::empty()));
                        assert_eq!((*memory).tx_buffer.0, [0x55; VIRTIO_BUFFER_BYTES]);
                        assert_eq!((*memory).rx_queue.available.index, 8);
                    }
                    assert_eq!(config.reads, reads);
                    assert_eq!(config.writes, 1);
                    assert!(storage.try_claim().is_err());
                }
            }
            assert!(storage.try_claim().is_err());
        }
        assert!(NetworkDevice::Unavailable.stop_for_power());
    }

    #[test]
    fn failed_discovery_requires_reset_before_fallback_and_retains_timed_out_owner() {
        for (delay, expected) in [(0, true), (VIRTIO_RESET_POLL_LIMIT, false)] {
            let mut device = host_device();
            device.common = 1; // Host seam only; no real MMIO may be accessed.
            let mut selected = NetworkDevice::Unavailable;
            let mut config = Config {
                reads: 0,
                writes: 0,
                delay,
            };
            assert_eq!(selected.retire_failed_virtio(device, &mut config), expected);
            assert_eq!(config.writes, 1);
            assert_eq!(
                config.reads,
                if expected { 1 } else { VIRTIO_RESET_POLL_LIMIT }
            );
            config.delay = 0;
            if expected {
                assert!(matches!(selected, NetworkDevice::Unavailable));
            } else {
                let NetworkDevice::Virtio(retained) = &mut selected else {
                    panic!("lost failed owner")
                };
                for _ in 0..32 {
                    assert!(!retained.stop_with(&mut config, 1));
                    assert!(!retained.ready);
                }
                assert_eq!(config.writes, 1);
                assert_eq!(config.reads, VIRTIO_RESET_POLL_LIMIT);
                assert!(!selected.stop_for_power());
            }
        }
    }

    #[test]
    fn descriptor_construction_preserves_backing_extent_and_access_direction() {
        assert_eq!(core::mem::size_of::<VirtqueueMemory>(), 4096);
        assert!(
            core::mem::offset_of!(VirtqueueMemory, tx_allocation)
                >= core::mem::offset_of!(VirtqueueMemory, used) + core::mem::size_of::<VirtqUsed>()
        );

        let rx = VirtqDescriptor::receive(0x1000);
        assert_eq!(rx.length, VIRTIO_BUFFER_BYTES as u32);
        assert_eq!(rx.flags, VIRTQ_DESC_F_WRITE);
        assert_eq!(rx.next, 0);
        for length in [
            0,
            VIRTIO_NET_HEADER_BYTES - 1,
            VIRTIO_BUFFER_BYTES + 1,
            usize::MAX,
        ] {
            assert_eq!(VirtqDescriptor::transmit(0x2000, length), None);
        }
        for length in [VIRTIO_NET_HEADER_BYTES, 72, VIRTIO_BUFFER_BYTES] {
            let tx = VirtqDescriptor::transmit(0x2000, length).unwrap();
            assert_eq!(tx.address, 0x2000);
            assert_eq!(tx.length, length as u32);
            assert_eq!(tx.flags, 0);
            assert_eq!(tx.next, 0);
        }
    }

    #[test]
    fn repeated_initialization_cannot_touch_exposed_dma_or_reset_registers() {
        let mut device = host_device();
        device.init_started = true;
        // A second init must hit the driver refusal before PCI I/O or even a
        // common-config access. Borrowed RAM records any config mutation.
        let mut common = [0x5555_5555_5555_5555u64; 7];
        device.common = common.as_mut_ptr() as u64;
        // SAFETY: exclusive permanently live fixture; no device is attached.
        unsafe {
            let memory = device.dma.as_mut_ptr();
            (*memory).tx_buffer.0.fill(0x55);
            (*memory).rx_buffers.0[7].fill(0x66);
            (*memory).rx_queue.available.index = 8;
            (*memory).tx_queue.available.index = 3;
            for ready in [false, true] {
                device.ready = ready;
                for _ in 0..2 {
                    let error =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device.init()))
                            .expect_err("reinitialization must halt before I/O");
                    assert_eq!(
                        error.downcast_ref::<&str>(),
                        Some(&"unexpected privileged IRQ control in host test")
                    );
                    assert_eq!((*memory).tx_buffer.0, [0x55; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_buffers.0[7], [0x66; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_queue.available.index, 8);
                    assert_eq!((*memory).tx_queue.available.index, 3);
                    assert_eq!(common, [0x5555_5555_5555_5555u64; 7]);
                }
            }
        }
    }

    #[test]
    fn unavailable_or_failed_device_preserves_dma_and_denies_reclaim() {
        let storage = std::boxed::Box::leak(std::boxed::Box::new(PermanentDma::new(
            VirtioDmaMemory::new(),
        )));
        let mut packet = PacketBuffer::empty();
        packet.bytes.fill(0xaa);
        packet.len = 7;
        packet.owner = PacketOwner::Stack;
        {
            let mut device = VirtioNet::new(storage.try_claim().unwrap());
            // SAFETY: the fixture exclusively owns this permanent allocation; no
            // hardware uses it. Snapshot initialized fields, without reading padding.
            unsafe {
                let memory = device.dma.as_mut_ptr();
                (*memory).tx_buffer.0.fill(0x55);
                (*memory).rx_buffers.0[7].fill(0x66);
                (*memory).rx_queue.available.index = 8;
                (*memory).tx_queue.available.index = 3;
                for fail in [false, true] {
                    if fail {
                        device.ready = true;
                        assert!(!device.fail());
                    }
                    assert!(!device.transmit(&[0x99; 60]));
                    assert!(!device.receive(&mut packet));
                    assert_eq!((*memory).tx_buffer.0, [0x55; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_buffers.0[7], [0x66; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_queue.available.index, 8);
                    assert_eq!((*memory).tx_queue.available.index, 3);
                    assert!(storage.try_claim().is_err());
                }
            }
        }
        assert_eq!(packet.bytes, [0xaa; MAX_FRAME]);
        assert_eq!(packet.len, 7);
        assert!(packet.owner == PacketOwner::Stack);
        assert!(storage.try_claim().is_err());
    }

    #[test]
    fn unknown_reset_and_late_zero_do_not_authorize_dma_reuse() {
        let mut common = [0u64; 7]; // Aligned, initialized 56-byte MMIO stand-in.
        let storage = std::boxed::Box::leak(std::boxed::Box::new(PermanentDma::new(
            VirtioDmaMemory::new(),
        )));
        {
            let mut device = VirtioNet::new(storage.try_claim().unwrap());
            let mut config = PciCommonConfig(common.as_mut_ptr() as u64);
            let mut packet = PacketBuffer::empty();
            admit_host_lifecycle(&mut device);
            // SAFETY: sole claim, live RAM common config, no device/privileged I/O.
            unsafe {
                let memory = device.dma.as_mut_ptr();
                (*memory).tx_buffer.0.fill(0x55);
                (*memory).rx_buffers.0[7].fill(0x66);
                (*memory).rx_queue.available.index = 8;
                (*memory).tx_queue.available.index = 3;
                assert_eq!(
                    device.startup.negotiate(&mut config, 0),
                    Err(virtio_profile::InitError::ResetTimeout)
                );
                // FAILED is not completion; a late zero is not a new startup grant.
                assert_eq!(config.status(), VIRTIO_STATUS_FAILED);
                config.set_status(0);
                for _ in 0..32 {
                    assert_eq!(
                        device.startup.negotiate(&mut config, 4),
                        Err(virtio_profile::InitError::AlreadyAttempted)
                    );
                    assert!(!device.transmit(&[0x99; 60]));
                    assert!(!device.receive(&mut packet));
                    assert!(!device.stop_with(&mut config, 4));
                    assert!(!device.prepare_restart_with(&mut config, 4));
                    assert!(!device.remove_with(&mut config, 4));
                    assert_eq!(config.status(), 0);
                    assert_eq!((*memory).tx_buffer.0, [0x55; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_buffers.0[7], [0x66; VIRTIO_BUFFER_BYTES]);
                    assert_eq!((*memory).rx_queue.available.index, 8);
                    assert_eq!((*memory).tx_queue.available.index, 3);
                }
            }
        }
        assert!(storage.try_claim().is_err());
    }

    #[test]
    fn dma_completion_ownership_rejects_reuse_after_timeout_or_invalid_tx() {
        let _fixture = COMPLETION_FIXTURE.lock().unwrap();
        assert_eq!(core::mem::size_of::<VirtioDmaMemory>(), 7 * 4096);
        assert_eq!(core::mem::align_of::<VirtioDmaMemory>(), 4096);
        assert_eq!(
            core::mem::size_of::<PermanentDma<VirtioDmaMemory>>(),
            8 * 4096
        );
        let mut notification = 0u16;
        let mut device = host_device();
        device.rx_notify = core::ptr::addr_of_mut!(notification) as u64;
        // SAFETY: each fixture has its sole permanent claim and no hardware
        // device owns it. Only this test touches shared driver metrics.
        unsafe {
            let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
            queue.write(VirtqueueMemory::empty());
            device.prepare_receive_queue();
            for index in 0..2 {
                (*queue).used.ring[index] = VirtqUsedElement {
                    id: index as u32,
                    length: (VIRTIO_NET_HEADER_BYTES + 60) as u32,
                };
                let buffers = addr_of_mut!((*device.dma.as_mut_ptr()).rx_buffers.0);
                (&mut (*buffers)[index])[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60]
                    .fill(index as u8 + 1);
            }
            (*queue).used.index = 2;
        }
        VIRTIO_RX_BATCH_HIGH_WATER.store(0, Ordering::Relaxed);
        VIRTIO_TX_OUTSTANDING_HIGH_WATER.store(0, Ordering::Relaxed);
        VIRTIO_RX_INTERRUPT_COMPLETIONS.store(0, Ordering::Relaxed);
        VIRTIO_RECOVERY_COMPLETIONS.store(0, Ordering::Relaxed);
        VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
        let mut packet = PacketBuffer::empty();
        assert!(device.receive(&mut packet));
        assert_eq!(packet.bytes[0], 1);
        assert!(
            device.receive(&mut packet),
            "a coalesced completion must not wait for recovery polling"
        );
        assert_eq!(packet.bytes[0], 2);
        assert_eq!(queue_high_water(), (2, 0));
        assert_eq!(VIRTIO_RX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed), 2);
        assert_eq!(VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed), 0);
        assert!(!device.receive(&mut packet));

        // Separately admit another two-descriptor batch, then let a new
        // completion/IRQ arrive after its first buffer was copied/reposted.
        unsafe {
            let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
            (*queue).used.ring[2] = VirtqUsedElement { id: 0, length: 72 };
            (*queue).used.ring[3] = VirtqUsedElement { id: 1, length: 72 };
            (*queue).used.index = 4;
            let buffers = addr_of_mut!((*device.dma.as_mut_ptr()).rx_buffers.0);
            (&mut (*buffers)[0])[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60].fill(3);
            (&mut (*buffers)[1])[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60].fill(4);
        }
        VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
        assert!(device.receive(&mut packet));
        assert_eq!(packet.bytes[0], 3);
        unsafe {
            let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
            (*queue).used.ring[4] = VirtqUsedElement { id: 0, length: 72 };
            (*queue).used.index = 5;
            let buffers = addr_of_mut!((*device.dma.as_mut_ptr()).rx_buffers.0);
            (&mut (*buffers)[0])[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60].fill(5);
        }
        VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
        assert!(
            device.receive(&mut packet),
            "finish the immutable old batch first"
        );
        assert_eq!(packet.bytes[0], 4);
        assert!(
            device.receive(&mut packet),
            "new IRQ readiness survives the old batch drain"
        );
        assert_eq!(packet.bytes[0], 5);
        assert_eq!(VIRTIO_RX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed), 5);
        assert_eq!(VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed), 0);
        assert!(!device.receive(&mut packet));
        // With no IRQ, bounded recovery eventually observes the same ownership
        // transition. No caller bytes or queue entries change before its budget.
        unsafe {
            let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
            (*queue).used.ring[5] = VirtqUsedElement { id: 1, length: 72 };
            (*queue).used.index = 6;
            let buffers = addr_of_mut!((*device.dma.as_mut_ptr()).rx_buffers.0);
            (&mut (*buffers)[1])[VIRTIO_NET_HEADER_BYTES..VIRTIO_NET_HEADER_BYTES + 60].fill(6);
        }
        VIRTIO_INTERRUPT_PENDING.store(false, Ordering::Release);
        device.rx_idle_checks = 0;
        let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
        let packet_before = packet;
        for _ in 1..VIRTIO_RECOVERY_POLL_INTERVAL {
            assert!(!device.receive(&mut packet));
        }
        assert_eq!(packet.bytes, packet_before.bytes);
        assert_eq!(packet.len, packet_before.len);
        assert_eq!(
            VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
            notifications_before
        );
        assert!(device.receive(&mut packet));
        assert_eq!(packet.bytes[0], 6);
        assert_eq!(device.rx.used_index(), 6);
        assert_eq!(VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed), 1);
        assert_eq!(VIRTIO_RX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed), 5);
        assert!(!device.receive(&mut packet));
        // The same contract holds when the 16-bit used index wraps.
        device.rx = RxBatch::new(u16::MAX);
        // SAFETY: exclusively owned fixture queue, as above.
        unsafe {
            let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
            (*queue).used.ring[7] = VirtqUsedElement { id: 0, length: 72 };
            (*queue).used.ring[0] = VirtqUsedElement { id: 1, length: 72 };
            (*queue).used.index = 1;
        }
        VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
        assert!(device.receive(&mut packet));
        assert!(device.receive(&mut packet));
        assert_eq!(device.rx.used_index(), 1);
        assert!(!device.receive(&mut packet));
        // A device cannot claim more completions than it owns descriptors.
        unsafe {
            (*addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue))
                .used
                .index = 10;
        }
        VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
        assert!(!device.receive(&mut packet));
        assert!(device.rx.is_quarantined());

        // Reject the entire captured prefix before copying or reposting its
        // first valid descriptor. This remains the only DMA-fixture host test.
        for bad in [
            VirtqUsedElement { id: 0, length: 72 },
            VirtqUsedElement { id: 8, length: 72 },
            VirtqUsedElement { id: 1, length: 11 },
            VirtqUsedElement {
                id: 1,
                length: 2049,
            },
        ] {
            let mut device = host_device();
            device.rx_notify = addr_of_mut!(notification) as u64;
            packet.bytes.fill(0xaa);
            packet.len = 7;
            packet.owner = PacketOwner::Stack;
            let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
            let frames_before = VIRTIO_RX_FRAMES.load(Ordering::Relaxed);
            unsafe {
                let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
                queue.write(VirtqueueMemory::empty());
                device.prepare_receive_queue();
                (*queue).used.ring[0] = VirtqUsedElement { id: 0, length: 72 };
                (*queue).used.ring[1] = bad;
                (*queue).used.index = 2;
                let available_before = (*queue).available.ring;
                VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
                assert!(!device.receive(&mut packet));
                assert!(device.rx.is_quarantined());
                assert_eq!(device.rx.used_index(), 0);
                assert_eq!((*queue).available.index, VIRTQUEUE_SIZE as u16);
                assert_eq!((*queue).available.ring, available_before);
                // A later apparently valid completion cannot undo quarantine.
                (*queue).used.ring[0] = VirtqUsedElement { id: 0, length: 72 };
                (*queue).used.index = 1;
                VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
                assert!(!device.receive(&mut packet));
                assert!(!device.transmit(&[0x99; 60]));
                assert_eq!((*queue).available.index, VIRTQUEUE_SIZE as u16);
                assert_eq!((*queue).available.ring, available_before);
            }
            assert_eq!(packet.bytes, [0xaa; MAX_FRAME]);
            assert_eq!(packet.len, 7);
            assert!(packet.owner == PacketOwner::Stack);
            assert_eq!(
                VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
                notifications_before
            );
            assert_eq!(VIRTIO_RX_FRAMES.load(Ordering::Relaxed), frames_before);
        }

        // Descriptor metadata must retain the admitted backing address, full
        // writable extent and no chaining/indirection. Corruption in the second
        // completion rejects the valid first one without copying or reposting.
        for corruption in 0..5 {
            let mut device = host_device();
            device.rx_notify = addr_of_mut!(notification) as u64;
            let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
            let frames_before = VIRTIO_RX_FRAMES.load(Ordering::Relaxed);
            // SAFETY: exclusive fixture allocation; corruption never controls a
            // dereference and the production path must reject before any copy.
            unsafe {
                let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
                device.prepare_receive_queue();
                let good = (*queue).descriptors[1];
                let mut bad = good;
                match corruption {
                    0 => bad.address = u64::MAX,
                    1 => bad.length = VIRTIO_BUFFER_BYTES as u32 + 1,
                    2 => bad.flags = 0,      // Device-readable RX is forbidden.
                    3 => bad.flags |= 1 | 4, // Chained/indirect are not negotiated.
                    _ => bad.next = 1,
                }
                (*queue).descriptors[1] = bad;
                (*queue).used.ring[0] = VirtqUsedElement { id: 0, length: 72 };
                (*queue).used.ring[1] = VirtqUsedElement { id: 1, length: 72 };
                (*queue).used.index = 2;
                let available_before = (*queue).available.ring;
                VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
                assert!(!device.receive(&mut packet));
                assert!(device.rx.is_quarantined());
                assert_eq!(device.rx.used_index(), 0);
                assert_eq!((*queue).available.index, VIRTQUEUE_SIZE as u16);
                assert_eq!((*queue).available.ring, available_before);
                // Repair plus repeated entries cannot undo quarantine.
                (*queue).descriptors[1] = good;
                for _ in 0..2 {
                    assert!(!device.receive(&mut packet));
                    assert!(!device.transmit(&[0x99; 60]));
                }
                assert_eq!((*queue).available.index, VIRTQUEUE_SIZE as u16);
                assert_eq!((*queue).available.ring, available_before);
            }
            assert_eq!(packet.bytes, [0xaa; MAX_FRAME]);
            assert_eq!(packet.len, 7);
            assert!(packet.owner == PacketOwner::Stack);
            assert_eq!(
                VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
                notifications_before
            );
            assert_eq!(VIRTIO_RX_FRAMES.load(Ordering::Relaxed), frames_before);
        }

        // An oversized packet inside a valid DMA extent retains the existing
        // drop/repost policy, preserving caller bytes without quarantining RX.
        for length in [1531, VIRTIO_BUFFER_BYTES as u32] {
            let mut device = host_device();
            device.rx_notify = addr_of_mut!(notification) as u64;
            let frames_before = VIRTIO_RX_FRAMES.load(Ordering::Relaxed);
            let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
            unsafe {
                let queue = addr_of_mut!((*device.dma.as_mut_ptr()).rx_queue);
                queue.write(VirtqueueMemory::empty());
                device.prepare_receive_queue();
                (*queue).used.ring[0] = VirtqUsedElement { id: 0, length };
                (*queue).used.index = 1;
                VIRTIO_INTERRUPT_PENDING.store(true, Ordering::Release);
                assert!(!device.receive(&mut packet));
                assert!(!device.rx.is_quarantined());
                assert_eq!(device.rx.used_index(), 1);
                assert_eq!((*queue).available.index, VIRTQUEUE_SIZE as u16 + 1);
            }
            assert_eq!(packet.bytes, [0xaa; MAX_FRAME]);
            assert_eq!(packet.len, 7);
            assert!(packet.owner == PacketOwner::Stack);
            assert_eq!(VIRTIO_RX_FRAMES.load(Ordering::Relaxed), frames_before);
            assert_eq!(
                VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
                notifications_before + 1
            );
        }

        // Used advances while TX is idle cannot acknowledge a future packet.
        // Reject before the first buffer, descriptor, available-ring or notify
        // write, and retain that denial after the device restores its index.
        for used in [1, 2, VIRTQUEUE_SIZE as u16, u16::MAX] {
            let mut device = host_device();
            device.tx_notify = addr_of_mut!(notification) as u64;
            let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
            let frames_before = VIRTIO_TX_FRAMES.load(Ordering::Relaxed);
            let occupancy_before = queue_high_water();
            // SAFETY: fixture owns the permanent memory, with no hardware DMA.
            unsafe {
                let memory = device.dma.as_mut_ptr();
                (*memory).tx_buffer.0.fill(0x55);
                let queue = addr_of_mut!((*memory).tx_queue);
                let descriptor_before = (*queue).descriptors[0];
                let available_before = (*queue).available.ring;
                (*queue).used.index = used;
                (*queue).used.ring[0] = VirtqUsedElement { id: 0, length: 0 };
                assert!(!device.transmit(&[0x99; 60]));
                assert!(device.tx.is_quarantined());
                assert_eq!(device.tx.used_index(), 0);
                (*queue).used.index = 0;
                assert!(!device.transmit(&[0x99; 60]));
                assert!(!device.receive(&mut packet));
                assert_eq!((*memory).tx_buffer.0, [0x55; VIRTIO_BUFFER_BYTES]);
                assert_eq!((*queue).descriptors[0], descriptor_before);
                assert_eq!((*queue).available.index, 0);
                assert_eq!((*queue).available.ring, available_before);
            }
            assert_eq!(
                VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
                notifications_before
            );
            assert_eq!(VIRTIO_TX_FRAMES.load(Ordering::Relaxed), frames_before);
            assert_eq!(queue_high_water(), occupancy_before);
        }

        // Exercise the production TX path, including its real polling timeout.
        // Queue/buffer storage is still exclusive to this single host fixture;
        // notification targets borrowed RAM, and no MMIO/PIO or DMA executes.
        for (used, id, interrupt, success) in [
            (1, 0, false, true), // Lost IRQ: bounded recovery, not fabricated retirement.
            (1, 0, true, true),
            (1, 1, true, false),
            (2, 0, false, false),
            (0, 0, false, false),
        ] {
            let mut device = host_device();
            device.tx_notify = addr_of_mut!(notification) as u64;
            unsafe {
                let queue = addr_of_mut!((*device.dma.as_mut_ptr()).tx_queue);
                queue.write(VirtqueueMemory::empty());
                device.tx_completion_on_notify =
                    Some((used, VirtqUsedElement { id, length: 0 }, interrupt));
            }
            let tx_before = VIRTIO_TX_FRAMES.load(Ordering::Relaxed);
            let irq_before = VIRTIO_TX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed);
            let recovery_before = VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed);
            assert_eq!(device.transmit(&[0x45; 60]), success);
            assert_eq!(queue_high_water().1, 1);
            assert_eq!(device.tx.is_quarantined(), !success);
            assert_eq!(device.tx.used_index(), u16::from(success));
            assert_eq!(
                VIRTIO_TX_FRAMES.load(Ordering::Relaxed),
                tx_before + u64::from(success)
            );
            assert_eq!(
                VIRTIO_TX_INTERRUPT_COMPLETIONS.load(Ordering::Relaxed),
                irq_before + u64::from(success && interrupt)
            );
            assert_eq!(
                VIRTIO_RECOVERY_COMPLETIONS.load(Ordering::Relaxed),
                recovery_before + u64::from(success && !interrupt)
            );
            if !success {
                // Timeout or corrupt completion does not retire DMA ownership.
                // A late plausible completion must not undo quarantine either.
                unsafe {
                    let queue = addr_of_mut!((*device.dma.as_mut_ptr()).tx_queue);
                    let buffer_before = addr_of!((*device.dma.as_mut_ptr()).tx_buffer.0).read();
                    let descriptor_before = (*queue).descriptors[0];
                    let available_before = (*queue).available.index;
                    let notifications_before = VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed);
                    (*queue).used.index = 1;
                    (*queue).used.ring[0] = VirtqUsedElement { id: 0, length: 0 };
                    assert!(!device.transmit(&[0x99; 60]));
                    assert!(!device.receive(&mut packet));
                    assert_eq!(
                        addr_of!((*device.dma.as_mut_ptr()).tx_buffer.0).read(),
                        buffer_before
                    );
                    let descriptor_after = (*queue).descriptors[0];
                    assert_eq!(descriptor_after.address, descriptor_before.address);
                    assert_eq!(descriptor_after.length, descriptor_before.length);
                    assert_eq!(descriptor_after.flags, descriptor_before.flags);
                    assert_eq!(descriptor_after.next, descriptor_before.next);
                    assert_eq!((*queue).available.index, available_before);
                    assert_eq!(
                        VIRTIO_QUEUE_NOTIFICATIONS.load(Ordering::Relaxed),
                        notifications_before
                    );
                }
            }
        }
    }
}
