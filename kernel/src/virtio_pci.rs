//! Bounded modern PCI admission shared by the reference VirtIO profiles.
//! BAR probing is permitted only before this owner has published any DMA.

const VIRTIO_PCI_CAP_COMMON_CFG: u8 = 1;
const VIRTIO_PCI_CAP_NOTIFY_CFG: u8 = 2;
const VIRTIO_PCI_CAP_DEVICE_CFG: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bar {
    pub base: u64,
    pub length: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub base: u64,
    pub length: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Msix {
    pub capability: u8,
    pub table: Region,
    pub pending: Region,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Regions {
    pub common: Region,
    pub notify: Region,
    pub notify_multiplier: u32,
    pub device: Option<Region>,
    pub msix: Option<Msix>,
}

pub trait ConfigAccess {
    fn read(&mut self, offset: u8) -> u32;
    fn write(&mut self, offset: u8, value: u32);
    /// A 16-bit write, never replaying write-one-to-clear status bits.
    fn write_command(&mut self, value: u16);
}

/// Disable decoding/bus mastering while sizing, restoring BARs and command on
/// all paths. The exclusive boot owner must not have published any kernel DMA;
/// firmware's retained allocations remain reserved until startup reset completes.
pub fn probe_bars(config: &mut impl ConfigAccess) -> Option<[Option<Bar>; 6]> {
    let command = config.read(4) as u16;
    config.write_command(command & !7);
    let result = if config.read(4) as u16 & 7 == 0 {
        probe_disabled(config)
    } else {
        None
    };
    config.write_command(command);
    result
}

fn probe_disabled(config: &mut impl ConfigAccess) -> Option<[Option<Bar>; 6]> {
    let mut bars = [None; 6];
    let mut slot = 0;
    while slot < 6 {
        let offset = 0x10 + slot as u8 * 4;
        let low = config.read(offset);
        if low == 0 || low & 1 != 0 {
            slot += 1;
            continue;
        }
        let kind = (low >> 1) & 3;
        if kind != 0 && kind != 2 || kind == 2 && slot == 5 {
            return None;
        }
        let high = if kind == 2 {
            config.read(offset + 4)
        } else {
            0
        };
        config.write(offset, u32::MAX);
        if kind == 2 {
            config.write(offset + 4, u32::MAX);
        }
        let mask_low = config.read(offset) & !15;
        let mask_high = if kind == 2 {
            config.read(offset + 4)
        } else {
            u32::MAX
        };
        config.write(offset, low);
        if kind == 2 {
            config.write(offset + 4, high);
        }
        let mask = u64::from(mask_high) << 32 | u64::from(mask_low);
        let length = (!mask).checked_add(1)?;
        let base = u64::from(high) << 32 | u64::from(low & !15);
        if length < 16
            || !length.is_power_of_two()
            || base == 0
            || !base.is_multiple_of(length)
            || base.checked_add(length).is_none()
        {
            return None;
        }
        bars[slot] = Some(Bar { base, length });
        slot += if kind == 2 { 2 } else { 1 };
    }
    Some(bars)
}

fn word(bytes: &[u8; 256], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn region(bars: &[Option<Bar>; 6], bir: u8, offset: u32, length: u32) -> Option<Region> {
    let bar = bars.get(usize::from(bir))?.as_ref()?;
    if length == 0 || u64::from(offset).checked_add(u64::from(length))? > bar.length {
        return None;
    }
    let base = bar.base.checked_add(u64::from(offset))?;
    base.checked_add(u64::from(length))?;
    Some(Region { base, length })
}

/// Parse the complete chain before returning any MMIO authority. Every used
/// capability is unique, nonoverlapping, bounded by its probed BAR and mapped.
pub fn admit(
    bytes: &[u8; 256],
    bars: &[Option<Bar>; 6],
    device_id: u16,
    device_bytes: u32,
    mut mapped: impl FnMut(u64, u32) -> bool,
) -> Option<Regions> {
    if word(bytes, 0) != (u32::from(device_id) << 16 | 0x1af4)
        || bytes[0x0e] & 0x7f != 0
        || bytes[6] & 0x10 == 0
    {
        return None;
    }
    let mut occupied = [false; 256];
    let mut cap = usize::from(bytes[0x34]);
    let (mut common, mut notify, mut device, mut msix) = (None, None, None, None);
    let mut multiplier = 0;
    for _ in 0..=48 {
        if cap == 0 {
            let regions = Regions {
                common: common?,
                notify: notify?,
                notify_multiplier: multiplier,
                device,
                msix,
            };
            if device_bytes != 0 && regions.device?.length < device_bytes {
                return None;
            }
            // Capabilities must not alias the driver's ordinary registers or
            // MSI-X table/PBA, even when their PCI offsets are distinct.
            let spans = [
                Some(regions.common),
                Some(regions.notify),
                regions.device,
                regions.msix.map(|m| m.table),
                regions.msix.map(|m| m.pending),
            ];
            for (i, span) in spans.iter().enumerate() {
                if let Some(a) = span {
                    if !mapped(a.base, a.length) {
                        return None;
                    }
                    for b in spans.iter().skip(i + 1).flatten() {
                        if a.base < b.base + u64::from(b.length)
                            && b.base < a.base + u64::from(a.length)
                        {
                            return None;
                        }
                    }
                }
            }
            return Some(regions);
        }
        if !(0x40..=0xfc).contains(&cap) || cap % 4 != 0 || occupied[cap] {
            return None;
        }
        let id = bytes[cap];
        let length = match id {
            9 => usize::from(bytes[cap + 2]),
            0x11 => 12,
            _ => 2,
        };
        if length < 2
            || cap.checked_add(length)? > 256
            || occupied[cap..cap + length].iter().any(|b| *b)
        {
            return None;
        }
        occupied[cap..cap + length].fill(true);
        if id == 9 {
            if length < 16 {
                return None;
            }
            let kind = bytes[cap + 3];
            if matches!(
                kind,
                VIRTIO_PCI_CAP_COMMON_CFG | VIRTIO_PCI_CAP_NOTIFY_CFG | VIRTIO_PCI_CAP_DEVICE_CFG
            ) {
                let r = region(
                    bars,
                    bytes[cap + 4],
                    word(bytes, cap + 8),
                    word(bytes, cap + 12),
                )?;
                match kind {
                    VIRTIO_PCI_CAP_COMMON_CFG => {
                        if common.replace(r).is_some() || r.length < 56 || r.base % 8 != 0 {
                            return None;
                        }
                    }
                    VIRTIO_PCI_CAP_NOTIFY_CFG => {
                        if notify.replace(r).is_some()
                            || length < 20
                            || r.base % 2 != 0
                            || r.length < 2
                        {
                            return None;
                        }
                        multiplier = word(bytes, cap + 16);
                        crate::virtio_profile::notification_address(
                            r.base, r.length, multiplier, 0,
                        )?;
                    }
                    VIRTIO_PCI_CAP_DEVICE_CFG => {
                        if device.replace(r).is_some() {
                            return None;
                        }
                    }
                    _ => unreachable!(),
                }
            }
        } else if id == 0x11 {
            let count = (u16::from_le_bytes([bytes[cap + 2], bytes[cap + 3]]) & 0x7ff) as u32 + 1;
            let table = word(bytes, cap + 4);
            let pending = word(bytes, cap + 8);
            let value = Msix {
                capability: cap as u8,
                table: region(bars, (table & 7) as u8, table & !7, count * 16)?,
                pending: region(
                    bars,
                    (pending & 7) as u8,
                    pending & !7,
                    count.div_ceil(64) * 8,
                )?,
            };
            if msix.replace(value).is_some() {
                return None;
            }
        }
        cap = usize::from(bytes[cap + 1]);
    }
    None
}

/// Check each effective page permission and physical identity without changing
/// the live hierarchy. A 16-MiB capability ceiling bounds malformed extents.
///
/// # Safety
/// The caller owns a valid live root and readable child tables, excludes topology
/// mutation, and retains the hierarchy throughout the walk and ensuing MMIO.
pub unsafe fn identity_span(
    memory: &impl crate::page_table::TableMemory,
    root: u64,
    base: u64,
    length: u32,
) -> bool {
    use crate::page_table::{ADDRESS_MASK, HUGE, PRESENT, USER};
    let Some(end) = base.checked_add(u64::from(length)) else {
        return false;
    };
    if base == 0 || length == 0 || length > 16 * 1024 * 1024 || end > crate::user_copy::USER_BASE {
        return false;
    }
    let mut page = base & !4095;
    while page < end {
        let mut table = root;
        let mut translated = false;
        for level in (1..=4).rev() {
            let shift = 12 + 9 * (level - 1);
            // SAFETY: valid caller-owned tree, bounded 9-bit slot; no mutation.
            let entry = unsafe { memory.read(table, ((page >> shift) & 511) as usize) };
            if entry & (PRESENT | 2) != PRESENT | 2 || entry & USER != 0 {
                return false;
            }
            if level == 1 || entry & HUGE != 0 {
                if level == 4 {
                    return false;
                }
                let mask = ADDRESS_MASK & !((1u64 << shift) - 1);
                if (entry & mask) + (page & ((1u64 << shift) - 1)) != page {
                    return false;
                }
                translated = true;
                break;
            }
            table = entry & ADDRESS_MASK;
        }
        if !translated {
            return false;
        }
        page += 4096;
    }
    true
}

#[cfg(test)]
#[path = "virtio_pci_tests.rs"]
mod tests;
