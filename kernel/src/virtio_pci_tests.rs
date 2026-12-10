use super::*;

fn fixture() -> ([u8; 256], [Option<Bar>; 6]) {
    let mut bytes = [0; 256];
    bytes[..4].copy_from_slice(&0x1041_1af4u32.to_le_bytes());
    bytes[6] = 0x10;
    bytes[0x34] = 0x40;
    for (cap, next, kind, offset, length) in [
        (0x40, 0x50, 1, 0u32, 56u32),
        (0x50, 0x64, 2, 64, 16),
        (0x64, 0, 4, 80, 8),
    ] {
        bytes[cap] = 9;
        bytes[cap + 1] = next;
        bytes[cap + 2] = if kind == 2 { 20 } else { 16 };
        bytes[cap + 3] = kind;
        bytes[cap + 8..cap + 12].copy_from_slice(&offset.to_le_bytes());
        bytes[cap + 12..cap + 16].copy_from_slice(&length.to_le_bytes());
    }
    bytes[0x60..0x64].copy_from_slice(&4u32.to_le_bytes());
    let mut bars = [None; 6];
    bars[0] = Some(Bar {
        base: 0x1000,
        length: 4096,
    });
    (bytes, bars)
}

#[test]
fn capability_admission_bounds_identity_extents_chain_and_duplicates() {
    let (bytes, bars) = fixture();
    assert!(admit(&bytes, &bars, 0x1041, 6, |_, _| true).is_some());
    assert!(admit(&bytes, &bars, 0x1042, 6, |_, _| true).is_none());
    assert!(admit(&bytes, &bars, 0x1041, 6, |_, _| false).is_none());
    for (offset, value) in [
        (0x34, 0x41),
        (0x41, 0x40),
        (0x65, 0x40),
        (0x41, 0xfc),
        (0x42, 255),
        (0x42, 15),
        (0x54, 6),
        (0x53, 1),
        (0x0e, 1),
    ] {
        let mut bad = bytes;
        bad[offset] = value;
        assert!(
            admit(&bad, &bars, 0x1041, 6, |_, _| true).is_none(),
            "{offset:x}"
        );
    }
    for (offset, value) in [
        (0x48, 4090u32),
        (0x4c, 55),
        (0x58, 4096),
        (0x5c, 0),
        (0x6c, 0),
        (0x70, 5),
        (0x60, 3),
    ] {
        let mut bad = bytes;
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(
            admit(&bad, &bars, 0x1041, 6, |_, _| true).is_none(),
            "{offset:x}"
        );
    }
}

#[test]
fn full_chain_budget_msix_table_pending_and_overlap() {
    let (mut bytes, bars) = fixture();
    bytes[0x65] = 0x74;
    bytes[0x74] = 0x11;
    bytes[0x78..0x7c].copy_from_slice(&128u32.to_le_bytes());
    bytes[0x7c..0x80].copy_from_slice(&256u32.to_le_bytes());
    assert!(admit(&bytes, &bars, 0x1041, 6, |_, _| true).is_some());
    for (offset, value) in [(0x78, 4096u32), (0x7c, 4096), (0x78, 0), (0x7c, 128)] {
        let mut bad = bytes;
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(admit(&bad, &bars, 0x1041, 6, |_, _| true).is_none());
    }
    bytes[0x76] = 0xff;
    bytes[0x77] = 7;
    assert!(admit(&bytes, &bars, 0x1041, 6, |_, _| true).is_none());
    let (mut bytes, bars) = fixture();
    bytes[0x65] = 0x74;
    for cap in (0x74..=0xfc).step_by(4) {
        bytes[cap] = 1;
        bytes[cap + 1] = if cap == 0xfc { 0x74 } else { cap as u8 + 4 };
    }
    assert!(admit(&bytes, &bars, 0x1041, 6, |_, _| true).is_none());
}

struct Config {
    words: [u32; 64],
    masks: [u32; 6],
    command_writes: std::vec::Vec<u16>,
}
impl ConfigAccess for Config {
    fn read(&mut self, offset: u8) -> u32 {
        let value = self.words[usize::from(offset) / 4];
        if (0x10..0x28).contains(&offset) && value == u32::MAX {
            self.masks[usize::from(offset - 0x10) / 4]
        } else {
            value
        }
    }
    fn write(&mut self, offset: u8, value: u32) {
        self.words[usize::from(offset) / 4] = value;
    }
    fn write_command(&mut self, value: u16) {
        self.words[1] = u32::from(value);
        self.command_writes.push(value);
    }
}
#[test]
fn sizing_disables_firmware_decoding_and_restores_registers_on_all_paths() {
    let mut config = Config {
        words: [0; 64],
        masks: [0; 6],
        command_writes: std::vec::Vec::new(),
    };
    config.words[1] = 3;
    config.words[4] = 0x1004;
    config.masks[0] = 0xffff_f000;
    config.masks[1] = u32::MAX;
    let before = config.words;
    let bars = probe_bars(&mut config).unwrap();
    assert_eq!(
        bars[0],
        Some(Bar {
            base: 0x1000,
            length: 4096
        })
    );
    assert_eq!(bars[1], None);
    assert_eq!(config.words, before);
    assert_eq!(config.command_writes, [0, 3]);
    config.masks[0] = 0xffff_f030; // malformed aperture
    assert!(probe_bars(&mut config).is_none());
    assert_eq!(config.words, before);
    config.words[1] = 7;
    config.masks[0] = 0xffff_f000;
    assert!(probe_bars(&mut config).is_some());
    assert_eq!(config.words[1], 7);
    assert_eq!(&config.command_writes[4..], [0, 7]);
    config.words[9] = 2; // reserved memory BAR type: restore command on rejection.
    assert!(probe_bars(&mut config).is_none());
    assert_eq!(config.words[1], 7);
}

struct Tables {
    entries: [[u64; 512]; 4],
}
// SAFETY: the test walks only the four permanently live arrays by their IDs.
unsafe impl crate::page_table::TableMemory for Tables {
    fn allocate(&mut self) -> Option<u64> {
        None
    }
    unsafe fn read(&self, table: u64, slot: usize) -> u64 {
        self.entries[(table / 4096 - 1) as usize][slot]
    }
    unsafe fn write(&mut self, _: u64, _: usize, _: u64) {
        panic!("read-only admission");
    }
    fn release(&mut self, _: u64) {
        panic!("read-only admission");
    }
}
#[test]
fn mapping_provenance_rejects_holes_aliases_readonly_user_and_exhaustion() {
    let mut memory = Tables {
        entries: [[0; 512]; 4],
    };
    memory.entries[0][0] = 0x2003;
    memory.entries[1][0] = 0x3003;
    memory.entries[2][0] = 0x4003;
    memory.entries[3][1] = 0x1003;
    memory.entries[3][2] = 0x2003;
    // SAFETY: all child IDs select the live test arrays, no mutation during walk.
    unsafe {
        assert!(identity_span(&memory, 4096, 0x1000, 8192));
        assert!(!identity_span(&memory, 4096, 0x1000, 8193));
        assert!(!identity_span(&memory, 4096, u64::MAX, 2));
        assert!(!identity_span(&memory, 4096, 0x1000, 16 * 1024 * 1024 + 1));
        for entry in [0, 0x1001, 0x1007, 0x3003] {
            memory.entries[3][1] = entry;
            assert!(!identity_span(&memory, 4096, 0x1000, 1));
        }
        memory.entries[3][1] = 0x1003;
        memory.entries[0][0] |= 4;
        assert!(!identity_span(&memory, 4096, 0x1000, 1));
    }
}
