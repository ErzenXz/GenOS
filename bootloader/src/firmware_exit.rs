//! Bounded final-map/ExitBootServices protocol. No allocation, logging or cleanup
//! is permitted here: after the first exit attempt only these two calls are legal.
use genos_abi::boot_memory::{decode_uefi_map, BootMemoryError};

pub const MAP_BYTES: usize = 65536;
pub const MAP_READ_LIMIT: usize = 8;
pub const EXIT_LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub map_size: usize,
    pub desc_size: usize,
    pub desc_version: u32,
    pub key: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallError {
    BufferTooSmall(usize),
    StaleKey,
    Firmware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Capacity,
    InvalidGrowth,
    ReadBudget,
    ExitBudget,
    Firmware,
    Map(BootMemoryError),
}

pub trait Firmware {
    fn get_map(&mut self, buffer: &mut [u8]) -> Result<Meta, CallError>;
    fn exit(&mut self, key: usize) -> Result<(), CallError>;
}

/// The buffer is retained loader memory. Its visible window can grow even after
/// a stale exit, without calling any firmware allocation/free service. Every map
/// is validated before its key can be submitted; only INVALID_PARAMETER retries.
pub fn exit(firmware: &mut impl Firmware, buffer: &mut [u8]) -> Result<Meta, Error> {
    let mut capacity = buffer.len().min(4096);
    let mut exits = 0;
    for _ in 0..MAP_READ_LIMIT {
        let meta = match firmware.get_map(&mut buffer[..capacity]) {
            Ok(meta) => meta,
            Err(CallError::BufferTooSmall(required)) => {
                if required <= capacity {
                    return Err(Error::InvalidGrowth);
                }
                if required > buffer.len() {
                    return Err(Error::Capacity);
                }
                capacity = required;
                continue;
            }
            Err(_) => return Err(Error::Firmware),
        };
        let bytes = buffer
            .get(..meta.map_size)
            .filter(|_| meta.map_size <= capacity)
            .ok_or(Error::Capacity)?;
        decode_uefi_map(bytes, meta.desc_size, meta.desc_version).map_err(Error::Map)?;
        exits += 1;
        match firmware.exit(meta.key) {
            Ok(()) => return Ok(meta),
            Err(CallError::StaleKey) if exits < EXIT_LIMIT => (),
            Err(CallError::StaleKey) => return Err(Error::ExitBudget),
            Err(_) => return Err(Error::Firmware),
        }
    }
    Err(Error::ReadBudget)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::collections::VecDeque;
    use std::vec;
    use std::vec::Vec;

    #[derive(Clone)]
    enum Read {
        Map(usize, usize), // key, descriptor count
        Fail(CallError),
    }

    struct Script {
        reads: VecDeque<Read>,
        exits: VecDeque<Result<(), CallError>>,
        keys: Vec<usize>,
        capacities: Vec<usize>,
    }

    impl Script {
        fn new(reads: Vec<Read>, exits: Vec<Result<(), CallError>>) -> Self {
            Self {
                reads: reads.into(),
                exits: exits.into(),
                keys: vec![],
                capacities: vec![],
            }
        }
    }

    impl Firmware for Script {
        fn get_map(&mut self, buffer: &mut [u8]) -> Result<Meta, CallError> {
            self.capacities.push(buffer.len());
            match self.reads.pop_front().expect("unexpected map read") {
                Read::Fail(error) => Err(error),
                Read::Map(key, count) => {
                    buffer.fill(0);
                    for (index, bytes) in buffer.chunks_exact_mut(48).take(count).enumerate() {
                        bytes[..4].copy_from_slice(&7u32.to_le_bytes());
                        bytes[8..16].copy_from_slice(&(4096 * (index as u64 + 1)).to_le_bytes());
                        bytes[24..32].copy_from_slice(&1u64.to_le_bytes());
                    }
                    Ok(Meta {
                        map_size: count * 48,
                        desc_size: 48,
                        desc_version: 1,
                        key,
                    })
                }
            }
        }
        fn exit(&mut self, key: usize) -> Result<(), CallError> {
            self.keys.push(key);
            self.exits.pop_front().expect("unexpected exit")
        }
    }

    #[test]
    fn map_growth_before_and_after_stale_exit_uses_latest_key_and_bytes() {
        for stale_count in 0..EXIT_LIMIT {
            for grow_before in [false, true] {
                for grow_after in [false, true] {
                    let mut reads = vec![];
                    if grow_before {
                        reads.push(Read::Fail(CallError::BufferTooSmall(5000)));
                    }
                    for n in 0..=stale_count {
                        if n == 1 && grow_after {
                            reads.push(Read::Fail(CallError::BufferTooSmall(6000)));
                        }
                        reads.push(Read::Map(n + 10, n + 1));
                    }
                    let mut exits = vec![Err(CallError::StaleKey); stale_count];
                    exits.push(Ok(()));
                    let mut firmware = Script::new(reads, exits);
                    let mut buffer = [0; MAP_BYTES];
                    let meta = exit(&mut firmware, &mut buffer).unwrap();
                    assert_eq!(meta.key, stale_count + 10);
                    assert_eq!(meta.map_size, (stale_count + 1) * 48);
                    assert_eq!(firmware.keys, (10..=10 + stale_count).collect::<Vec<_>>());
                    assert!(firmware.reads.is_empty());
                    assert!(firmware.exits.is_empty());
                }
            }
        }
    }

    #[test]
    fn stale_retry_revalidates_new_map_and_stops_on_read_failure() {
        for (read, expected) in [
            (Read::Map(99, 0), Error::Map(BootMemoryError::Empty)),
            (Read::Fail(CallError::Firmware), Error::Firmware),
            (
                Read::Fail(CallError::BufferTooSmall(MAP_BYTES + 1)),
                Error::Capacity,
            ),
        ] {
            let mut firmware =
                Script::new(vec![Read::Map(10, 1), read], vec![Err(CallError::StaleKey)]);
            assert_eq!(exit(&mut firmware, &mut [0; MAP_BYTES]), Err(expected));
            assert_eq!(firmware.keys, [10]);
            assert_eq!(firmware.capacities.len(), 2);
            assert!(firmware.reads.is_empty());
            assert!(firmware.exits.is_empty());
        }
    }

    #[test]
    fn capacity_malformed_map_and_firmware_failure_never_attempt_exit() {
        for (read, expected) in [
            (
                Read::Fail(CallError::BufferTooSmall(MAP_BYTES + 1)),
                Error::Capacity,
            ),
            (
                Read::Fail(CallError::BufferTooSmall(4096)),
                Error::InvalidGrowth,
            ),
            (Read::Fail(CallError::Firmware), Error::Firmware),
            (Read::Map(1, 0), Error::Map(BootMemoryError::Empty)),
            (Read::Map(1, 257), Error::Capacity),
        ] {
            let mut firmware = Script::new(vec![read], vec![]);
            assert_eq!(exit(&mut firmware, &mut [0; MAP_BYTES]), Err(expected));
            assert!(firmware.keys.is_empty());
        }
        let mut firmware = Script::new(
            vec![
                Read::Fail(CallError::BufferTooSmall(257 * 48)),
                Read::Map(1, 257),
            ],
            vec![],
        );
        assert_eq!(
            exit(&mut firmware, &mut [0; MAP_BYTES]),
            Err(Error::Map(BootMemoryError::Capacity))
        );
        assert!(firmware.keys.is_empty());
    }

    #[test]
    fn exhaustion_and_nonstale_exit_errors_stop_with_exact_budgets() {
        let mut firmware = Script::new(
            (0..EXIT_LIMIT).map(|n| Read::Map(n, 1)).collect(),
            vec![Err(CallError::StaleKey); EXIT_LIMIT],
        );
        assert_eq!(
            exit(&mut firmware, &mut [0; MAP_BYTES]),
            Err(Error::ExitBudget)
        );
        assert_eq!(firmware.keys.len(), EXIT_LIMIT);
        let mut firmware = Script::new(
            (1..=MAP_READ_LIMIT)
                .map(|n| Read::Fail(CallError::BufferTooSmall(4096 + n)))
                .collect(),
            vec![],
        );
        assert_eq!(
            exit(&mut firmware, &mut [0; MAP_BYTES]),
            Err(Error::ReadBudget)
        );
        assert_eq!(firmware.capacities.len(), MAP_READ_LIMIT);
        let mut firmware = Script::new(vec![Read::Map(1, 1)], vec![Err(CallError::Firmware)]);
        assert_eq!(
            exit(&mut firmware, &mut [0; MAP_BYTES]),
            Err(Error::Firmware)
        );
        assert_eq!(firmware.keys, [1]);
    }

    #[test]
    fn every_bounded_growth_stale_interleaving_and_terminal_boundary() {
        // Grammar: G = strictly growing window; S = valid map + stale exit.
        // Enumerate every G/S prefix allowed by the independent read/exit
        // budgets. Each reachable read boundary also receives every terminal
        // class. Numerical growth sizes are equivalent while within capacity:
        // use one-byte steps to keep all eight-read prefixes representable.
        fn check(
            reads: Vec<Read>,
            exits: Vec<Result<(), CallError>>,
            keys: &[usize],
            expected: Result<Meta, Error>,
            cases: &mut usize,
        ) {
            let read_count = reads.len();
            let mut script = Script::new(reads, exits);
            assert_eq!(exit(&mut script, &mut [0; MAP_BYTES]), expected);
            assert_eq!(script.keys, keys);
            assert_eq!(script.capacities.len(), read_count);
            assert!(script.reads.is_empty());
            assert!(script.exits.is_empty());
            *cases += 1;
        }

        fn visit(
            reads: Vec<Read>,
            exits: Vec<Result<(), CallError>>,
            keys: Vec<usize>,
            capacity: usize,
            cases: &mut usize,
        ) {
            if reads.len() == MAP_READ_LIMIT {
                check(reads, exits, &keys, Err(Error::ReadBudget), cases);
                return;
            }
            // All terminal read failures, including a malformed successful
            // firmware response, at every reachable pre/post-stale boundary.
            for (read, error) in [
                (Read::Fail(CallError::Firmware), Error::Firmware),
                (Read::Fail(CallError::StaleKey), Error::Firmware),
                (
                    Read::Fail(CallError::BufferTooSmall(capacity)),
                    Error::InvalidGrowth,
                ),
                (
                    Read::Fail(CallError::BufferTooSmall(0)),
                    Error::InvalidGrowth,
                ),
                (
                    Read::Fail(CallError::BufferTooSmall(MAP_BYTES + 1)),
                    Error::Capacity,
                ),
                (Read::Map(999, 0), Error::Map(BootMemoryError::Empty)),
            ] {
                let mut terminal = reads.clone();
                terminal.push(read);
                check(terminal, exits.clone(), &keys, Err(error), cases);
            }
            // Each successful map has a distinct key, so the call trace proves
            // no earlier key is replayed after any intervening growth or stale.
            let key = 100 + reads.len();
            let mut mapped = reads.clone();
            mapped.push(Read::Map(key, 1));
            let mut mapped_keys = keys.clone();
            mapped_keys.push(key);
            for (result, expected) in [
                (
                    Ok(()),
                    Ok(Meta {
                        map_size: 48,
                        desc_size: 48,
                        desc_version: 1,
                        key,
                    }),
                ),
                (Err(CallError::Firmware), Err(Error::Firmware)),
                (
                    Err(CallError::BufferTooSmall(capacity + 1)),
                    Err(Error::Firmware),
                ),
            ] {
                let mut terminal_exits = exits.clone();
                terminal_exits.push(result);
                check(
                    mapped.clone(),
                    terminal_exits,
                    &mapped_keys,
                    expected,
                    cases,
                );
            }
            let mut stale_exits = exits.clone();
            stale_exits.push(Err(CallError::StaleKey));
            if stale_exits.len() == EXIT_LIMIT {
                check(
                    mapped,
                    stale_exits,
                    &mapped_keys,
                    Err(Error::ExitBudget),
                    cases,
                );
            } else {
                visit(mapped, stale_exits, mapped_keys, capacity, cases);
            }
            let mut growing = reads;
            growing.push(Read::Fail(CallError::BufferTooSmall(capacity + 1)));
            visit(growing, exits, keys, capacity + 1, cases);
        }

        let mut cases = 0;
        visit(vec![], vec![], vec![], 4096, &mut cases);
        std::println!("firmware exit bounded grammar paths={cases}");
        assert_eq!(cases, 1621);
    }
}
