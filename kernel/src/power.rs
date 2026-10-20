//! Reference Q35/ICH9 power requests. Port access is isolated for fault tests.
//! A returned request is always a failure: only the machine can complete it.

pub const POLL_LIMIT: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Unsupported,
    DidNotStop,
}

pub trait Ports {
    fn host_id(&mut self) -> u32;
    fn lpc_config(&mut self, register: u8) -> u32;
    fn write_word(&mut self, port: u16, value: u16);
    fn write_byte(&mut self, port: u16, value: u8);
    fn pause(&mut self);
}

/// Only the reference ICH9 ACPI S5 encoding and reset register are admitted.
/// No generic ACPI/physical-machine support is inferred from these IDs.
pub fn request(ports: &mut impl Ports, reboot: bool) -> Failure {
    if ports.host_id() != 0x29c0_8086 || ports.lpc_config(0) != 0x2918_8086 {
        return Failure::Unsupported;
    }
    let base = ports.lpc_config(0x40);
    let enabled = ports.lpc_config(0x44) & 0x80 != 0;
    if !enabled || base & 1 == 0 || base & 0xffff_0000 != 0 || base & 0xff80 == 0 {
        return Failure::Unsupported;
    }
    if reboot {
        // ICH9 RST_CNT: full system reset (SYS_RST | RST_CPU).
        ports.write_byte(0xcf9, 0x06);
    } else {
        // Reference Q35 firmware declares S5 sleep type zero in PM1a_CNT.
        ports.write_word((base as u16 & 0xff80) + 4, 0x2000);
    }
    for _ in 0..POLL_LIMIT {
        ports.pause();
    }
    Failure::DidNotStop
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        host: u32,
        lpc: u32,
        base: u32,
        enabled: u32,
        writes: std::vec::Vec<(u16, u16)>,
        pauses: usize,
    }
    impl Default for Fake {
        fn default() -> Self {
            Self {
                host: 0x29c0_8086,
                lpc: 0x2918_8086,
                base: 0x601,
                enabled: 0x80,
                writes: std::vec::Vec::new(),
                pauses: 0,
            }
        }
    }
    impl Ports for Fake {
        fn host_id(&mut self) -> u32 {
            self.host
        }
        fn lpc_config(&mut self, register: u8) -> u32 {
            match register {
                0 => self.lpc,
                0x40 => self.base,
                0x44 => self.enabled,
                _ => panic!("unexpected PCI read"),
            }
        }
        fn write_word(&mut self, port: u16, value: u16) {
            self.writes.push((port, value));
        }
        fn write_byte(&mut self, port: u16, value: u8) {
            self.writes.push((port, value.into()));
        }
        fn pause(&mut self) {
            self.pauses += 1;
        }
    }

    #[test]
    fn shutdown_and_reset_issue_once_and_exhaust_without_retry() {
        for (reboot, expected) in [(false, (0x604, 0x2000)), (true, (0xcf9, 6))] {
            let mut ports = Fake::default();
            assert_eq!(request(&mut ports, reboot), Failure::DidNotStop);
            assert_eq!(ports.writes, [expected]);
            assert_eq!(ports.pauses, POLL_LIMIT);
        }
    }

    #[test]
    fn unknown_chipset_or_invalid_pm_mapping_has_no_power_side_effect() {
        for index in 0..7 {
            let mut ports = Fake::default();
            match index {
                0 => ports.host ^= 1,
                1 => ports.lpc ^= 1,
                2 => ports.base = 0,
                3 => ports.base = 0x600,
                4 => ports.base = 0x1_0601,
                5 => ports.base = 1,
                _ => ports.enabled = 0,
            }
            for reboot in [false, true] {
                assert_eq!(request(&mut ports, reboot), Failure::Unsupported);
            }
            assert!(ports.writes.is_empty());
            assert_eq!(ports.pauses, 0);
        }
    }
}
