//! Bounded MADT discovery and irreversible AP startup publication.
//!
//! This deliberately admits only enabled xAPIC processors. Online-capable but
//! disabled processors require hotplug support and are not startup candidates.
//! No state here admits an AP to scheduling or makes shared kernel data safe.
use core::sync::atomic::{AtomicU8, Ordering};

pub const MAX_CPUS: usize = 4;
pub const MAX_MADT_LENGTH: usize = 64 * 1024;
const HEADER_LENGTH: usize = 44;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MadtError {
    Truncated,
    Signature,
    Length,
    Checksum,
    EntryLength,
    ProcessorFlags,
    DuplicateApicId,
    Capacity,
    MissingBsp,
    UnsupportedX2Apic,
    UnsupportedApicId,
    DuplicateAddressOverride,
    LocalApicAddress,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Topology {
    pub local_apic_address: u64,
    pub bsp_apic_id: u32,
    ids: [u32; MAX_CPUS],
    count: usize,
}

impl Topology {
    pub fn apic_ids(&self) -> &[u32] {
        &self.ids[..self.count]
    }

    pub const fn cpu_count(&self) -> usize {
        self.count
    }

    pub const fn ap_count(&self) -> usize {
        self.count - 1
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

/// Parse one firmware table, without allocation or publishing partial output.
/// Bytes after the declared SDT length are not part of the checksum or records.
/// Physical mapping and RSDP/root-table validation belong to the caller.
pub fn parse_madt(bytes: &[u8], bsp_apic_id: u32) -> Result<Topology, MadtError> {
    if bytes.len() < HEADER_LENGTH {
        return Err(MadtError::Truncated);
    }
    if &bytes[..4] != b"APIC" {
        return Err(MadtError::Signature);
    }
    let length = u32_at(bytes, 4) as usize;
    if !(HEADER_LENGTH..=MAX_MADT_LENGTH).contains(&length) {
        return Err(MadtError::Length);
    }
    let bytes = bytes.get(..length).ok_or(MadtError::Truncated)?;
    if bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
        return Err(MadtError::Checksum);
    }
    let mut topology = Topology {
        local_apic_address: u64::from(u32_at(bytes, 36)),
        bsp_apic_id,
        ids: [0; MAX_CPUS],
        count: 0,
    };
    let mut address_override = false;
    let mut offset = HEADER_LENGTH;
    while offset < length {
        let header = bytes
            .get(offset..offset + 2)
            .ok_or(MadtError::EntryLength)?;
        let entry_length = usize::from(header[1]);
        if entry_length < 2 {
            return Err(MadtError::EntryLength);
        }
        let entry = bytes
            .get(offset..offset + entry_length)
            .ok_or(MadtError::EntryLength)?;
        match header[0] {
            0 | 9 => {
                let (expected, flags_offset) = if header[0] == 0 { (8, 4) } else { (16, 8) };
                if entry_length != expected {
                    return Err(MadtError::EntryLength);
                }
                let flags = u32_at(entry, flags_offset);
                // ACPI requires reserved flags, including Online Capable for an
                // enabled processor, to be zero. Disabled/unusable records have
                // no startup authority and their identities are ignored.
                if flags & !3 != 0 || flags == 3 {
                    return Err(MadtError::ProcessorFlags);
                }
                if flags & 1 != 0 {
                    if header[0] == 9 {
                        return Err(MadtError::UnsupportedX2Apic);
                    }
                    let id = u32::from(entry[3]);
                    // 0xff is the xAPIC ICR physical broadcast destination;
                    // a targeted INIT must never silently reset every CPU.
                    if id == 0xff {
                        return Err(MadtError::UnsupportedApicId);
                    }
                    if topology.apic_ids().contains(&id) {
                        return Err(MadtError::DuplicateApicId);
                    }
                    if topology.count == MAX_CPUS {
                        return Err(MadtError::Capacity);
                    }
                    topology.ids[topology.count] = id;
                    topology.count += 1;
                }
            }
            5 => {
                if entry_length != 12 {
                    return Err(MadtError::EntryLength);
                }
                if address_override {
                    return Err(MadtError::DuplicateAddressOverride);
                }
                if entry[2..4] != [0, 0] {
                    return Err(MadtError::LocalApicAddress);
                }
                topology.local_apic_address = u64::from_le_bytes(entry[4..12].try_into().unwrap());
                address_override = true;
            }
            _ => {} // Other interrupt-controller records confer no CPU authority.
        }
        offset += entry_length;
    }
    // The initial xAPIC MMIO profile has a 32-bit, nonzero, page-aligned base.
    if topology.local_apic_address == 0
        || topology.local_apic_address > u64::from(u32::MAX)
        || topology.local_apic_address & 0xfff != 0
    {
        return Err(MadtError::LocalApicAddress);
    }
    if !topology.apic_ids().contains(&bsp_apic_id) {
        return Err(MadtError::MissingBsp);
    }
    Ok(topology)
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupPhase {
    Prepared = 0,
    Starting = 1,
    Reported = 2,
    Parked = 3,
    Failed = 4,
}

/// One permanent AP slot. Failure never permits stack/table/mailbox reuse: a
/// late AP might still arrive. Parked likewise has no transition to execution.
pub struct StartupState {
    phase: AtomicU8,
}

impl Default for StartupState {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupState {
    pub const fn new() -> Self {
        Self {
            phase: AtomicU8::new(StartupPhase::Prepared as u8),
        }
    }

    pub fn phase(&self) -> StartupPhase {
        match self.phase.load(Ordering::Acquire) {
            0 => StartupPhase::Prepared,
            1 => StartupPhase::Starting,
            2 => StartupPhase::Reported,
            3 => StartupPhase::Parked,
            _ => StartupPhase::Failed,
        }
    }

    pub fn start(&self) -> bool {
        self.advance(StartupPhase::Prepared, StartupPhase::Starting)
    }

    /// The AP publishes after installing its own stack, GDT, TSS and CPU state.
    pub fn report(&self) -> bool {
        self.advance(StartupPhase::Starting, StartupPhase::Reported)
    }

    /// Publish only once the AP has committed to an IF-clear permanent park.
    pub fn park(&self) -> bool {
        self.advance(StartupPhase::Reported, StartupPhase::Parked)
    }

    /// A BSP deadline quarantines an in-flight slot rather than recycling it.
    pub fn fail(&self) -> bool {
        self.advance(StartupPhase::Starting, StartupPhase::Failed)
            || self.advance(StartupPhase::Reported, StartupPhase::Failed)
    }

    fn advance(&self, from: StartupPhase, to: StartupPhase) -> bool {
        self.phase
            .compare_exchange(from as u8, to as u8, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, thread, vec, vec::Vec};

    fn checksum(bytes: &mut [u8]) {
        bytes[9] = 0;
        bytes[9] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    }

    fn table(entries: &[&[u8]]) -> Vec<u8> {
        let mut bytes = vec![0; HEADER_LENGTH];
        bytes[..4].copy_from_slice(b"APIC");
        bytes[36..40].copy_from_slice(&0xfee0_0000u32.to_le_bytes());
        for entry in entries {
            bytes.extend_from_slice(entry);
        }
        let length = bytes.len() as u32;
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        checksum(&mut bytes);
        bytes
    }

    fn cpu(id: u8, flags: u32) -> [u8; 8] {
        let mut entry = [0, 8, id, id, 0, 0, 0, 0];
        entry[4..].copy_from_slice(&flags.to_le_bytes());
        entry
    }

    #[test]
    fn discovers_nonzero_bsp_in_firmware_order_and_ignores_disabled() {
        let bytes = table(&[&cpu(7, 1), &cpu(2, 2), &cpu(7, 0), &cpu(3, 1), &[99, 2]]);
        let topology = parse_madt(&bytes, 3).unwrap();
        assert_eq!(topology.apic_ids(), [7, 3]);
        assert_eq!(topology.cpu_count(), 2);
        assert_eq!(topology.ap_count(), 1);
        assert_eq!(topology.local_apic_address, 0xfee0_0000);
    }

    #[test]
    fn all_input_prefixes_fail_without_publication() {
        let bytes = table(&[&cpu(0, 1)]);
        for end in 0..bytes.len() {
            assert!(parse_madt(&bytes[..end], 0).is_err(), "prefix {end}");
        }
        assert!(parse_madt(&bytes, 0).is_ok());
    }

    #[test]
    fn rejects_signature_checksum_length_and_oversize() {
        let original = table(&[&cpu(0, 1)]);
        let mut bytes = original.clone();
        bytes[0] = b'X';
        assert_eq!(parse_madt(&bytes, 0), Err(MadtError::Signature));
        bytes = original.clone();
        bytes[10] ^= 1;
        assert_eq!(parse_madt(&bytes, 0), Err(MadtError::Checksum));
        for length in [43u32, (MAX_MADT_LENGTH + 1) as u32, u32::MAX] {
            bytes = original.clone();
            bytes[4..8].copy_from_slice(&length.to_le_bytes());
            assert_eq!(parse_madt(&bytes, 0), Err(MadtError::Length));
        }
        bytes = original;
        bytes.extend_from_slice(&[99, 0, 7]);
        assert!(parse_madt(&bytes, 0).is_ok());
    }

    #[test]
    fn malformed_records_cannot_loop_or_overrun() {
        for entry in [
            &[99][..],
            &[99, 0],
            &[99, 1],
            &[99, 3],
            &[0, 2],
            &[5, 2],
            &[9, 2],
        ] {
            assert_eq!(
                parse_madt(&table(&[&cpu(0, 1), entry]), 0),
                Err(MadtError::EntryLength)
            );
        }
    }

    #[test]
    fn capacity_duplicate_and_missing_bsp_fail_closed() {
        let entries: Vec<_> = (0..=MAX_CPUS as u8).map(|id| cpu(id, 1)).collect();
        let refs: Vec<_> = entries.iter().map(|entry| &entry[..]).collect();
        let topology = parse_madt(&table(&refs[..MAX_CPUS]), 0).unwrap();
        assert_eq!(topology.cpu_count(), MAX_CPUS);
        assert_eq!(parse_madt(&table(&refs), 0), Err(MadtError::Capacity));
        assert_eq!(
            parse_madt(&table(&[&cpu(9, 1), &cpu(9, 1)]), 9),
            Err(MadtError::DuplicateApicId)
        );
        for entries in [&[][..], &[&cpu(0, 2)[..]][..], &[&cpu(0, 1)[..]][..]] {
            assert_eq!(parse_madt(&table(entries), 9), Err(MadtError::MissingBsp));
        }
        // A failure has no persistent parser state or consumed slots.
        assert_eq!(parse_madt(&table(&refs[..MAX_CPUS]), 0).unwrap(), topology);
    }

    #[test]
    fn reserved_processor_flags_are_rejected() {
        for flags in [3, 4, u32::MAX] {
            assert_eq!(
                parse_madt(&table(&[&cpu(0, flags)]), 0),
                Err(MadtError::ProcessorFlags)
            );
        }
    }

    #[test]
    fn physical_broadcast_destination_is_never_an_ap_identity() {
        assert_eq!(
            parse_madt(&table(&[&cpu(0, 1), &cpu(255, 1)]), 0),
            Err(MadtError::UnsupportedApicId)
        );
    }

    #[test]
    fn enabled_x2apic_is_not_silently_omitted() {
        let mut entry = [0u8; 16];
        entry[0] = 9;
        entry[1] = 16;
        entry[8] = 1;
        assert_eq!(
            parse_madt(&table(&[&cpu(0, 1), &entry]), 0),
            Err(MadtError::UnsupportedX2Apic)
        );
        entry[8] = 2;
        assert!(parse_madt(&table(&[&cpu(0, 1), &entry]), 0).is_ok());
    }

    #[test]
    fn one_valid_address_override_is_required_and_bounded() {
        let mut entry = [0u8; 12];
        entry[0] = 5;
        entry[1] = 12;
        entry[4..].copy_from_slice(&0xfed0_0000u64.to_le_bytes());
        assert_eq!(
            parse_madt(&table(&[&cpu(0, 1), &entry]), 0)
                .unwrap()
                .local_apic_address,
            0xfed0_0000
        );
        assert_eq!(
            parse_madt(&table(&[&cpu(0, 1), &entry, &entry]), 0),
            Err(MadtError::DuplicateAddressOverride)
        );
        for address in [0u64, 0xfee0_0001, 0x1_0000_0000] {
            entry[4..].copy_from_slice(&address.to_le_bytes());
            assert_eq!(
                parse_madt(&table(&[&cpu(0, 1), &entry]), 0),
                Err(MadtError::LocalApicAddress)
            );
        }
    }

    #[test]
    fn startup_is_one_way_and_never_admits_scheduling() {
        let state = StartupState::new();
        assert!(!state.report());
        assert!(!state.park());
        assert!(!state.fail());
        assert!(state.start());
        assert!(!state.start());
        assert!(state.report());
        assert!(!state.report());
        assert!(state.park());
        assert_eq!(state.phase(), StartupPhase::Parked);
        assert!(!state.start());
        assert!(!state.report());
        assert!(!state.park());
        assert!(!state.fail());
    }

    #[test]
    fn timeout_quarantines_late_report_without_recycling() {
        for reported in [false, true] {
            let state = StartupState::new();
            assert!(state.start());
            if reported {
                assert!(state.report());
            }
            assert!(state.fail());
            for _ in 0..16 {
                assert!(!state.start());
                assert!(!state.report());
                assert!(!state.park());
                assert!(!state.fail());
                assert_eq!(state.phase(), StartupPhase::Failed);
            }
        }
    }

    #[test]
    fn competing_report_and_timeout_cannot_reopen_failed_slot() {
        for _ in 0..32 {
            let state = Arc::new(StartupState::new());
            assert!(state.start());
            let ap = Arc::clone(&state);
            let thread = thread::spawn(move || {
                ap.report();
                ap.park();
            });
            state.fail();
            thread.join().unwrap();
            assert!(matches!(
                state.phase(),
                StartupPhase::Failed | StartupPhase::Parked
            ));
            assert!(!state.start());
        }
    }
}
