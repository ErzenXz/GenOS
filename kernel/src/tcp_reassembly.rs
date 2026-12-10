//! Fixed-budget sparse TCP receive storage. Sequence numbers are ordered using
//! serial arithmetic; callers must keep all live positions within a half-space.
//! The ACK cursor is independent of delivery: acknowledged bytes remain owned by
//! this queue until drained, and insertion never evicts earlier arrivals.

pub const PAYLOAD_CAPACITY: usize = 128;
pub const RECEIVE_WINDOW: u32 = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InsertResult {
    pub accepted: usize,
    pub duplicates: usize,
    pub dropped: usize,
    pub fin_accepted: bool,
}

/// Sorted sparse positions and packed payload, with no heap or per-segment limit.
#[derive(Clone, Copy)]
pub struct TcpReassembly {
    positions: [u32; PAYLOAD_CAPACITY],
    payload: [u8; PAYLOAD_CAPACITY],
    len: usize,
    fin: Option<u32>,
    fin_consumed: bool,
}

impl Default for TcpReassembly {
    fn default() -> Self {
        Self::new()
    }
}

impl TcpReassembly {
    pub const fn new() -> Self {
        Self {
            positions: [0; PAYLOAD_CAPACITY],
            payload: [0; PAYLOAD_CAPACITY],
            len: 0,
            fin: None,
            fin_consumed: false,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn first_sequence(&self) -> Option<u32> {
        (self.len != 0).then_some(self.positions[0])
    }

    pub fn fin_sequence(&self) -> Option<u32> {
        self.fin
    }

    /// Admit only bytes in [ack_base, ack_base + 256). Work is bounded by that
    /// window even when an input slice is larger. Conflicting duplicate bytes
    /// retain their first value. Full storage drops new positions without eviction.
    /// A FIN may not truncate previously held data, and its first position wins.
    pub fn insert(
        &mut self,
        ack_base: u32,
        sequence: u32,
        bytes: &[u8],
        fin: bool,
    ) -> InsertResult {
        let mut result = InsertResult::default();
        let relative = sequence.wrapping_sub(ack_base) as i32;
        let start = if relative < 0 {
            (relative.unsigned_abs() as usize).min(bytes.len())
        } else {
            0
        };
        for (index, &byte) in bytes
            .iter()
            .enumerate()
            .skip(start)
            .take(RECEIVE_WINDOW as usize)
        {
            let position = sequence.wrapping_add(index as u32);
            if position.wrapping_sub(ack_base) >= RECEIVE_WINDOW {
                break;
            }
            if self.fin.is_some_and(|end| !before(position, end)) {
                continue;
            }
            let insertion = self.positions[..self.len]
                .iter()
                .position(|&old| !before(old, position))
                .unwrap_or(self.len);
            if insertion < self.len && self.positions[insertion] == position {
                result.duplicates += 1;
            } else if self.len < PAYLOAD_CAPACITY {
                self.positions
                    .copy_within(insertion..self.len, insertion + 1);
                self.payload.copy_within(insertion..self.len, insertion + 1);
                self.positions[insertion] = position;
                self.payload[insertion] = byte;
                self.len += 1;
                result.accepted += 1;
            }
        }
        result.dropped = bytes.len() - result.accepted - result.duplicates;
        if fin && self.fin.is_none() {
            if let Ok(length) = u32::try_from(bytes.len()) {
                let end = sequence.wrapping_add(length);
                if end.wrapping_sub(ack_base) < RECEIVE_WINDOW
                    && self.positions[..self.len].iter().all(|&p| before(p, end))
                {
                    self.fin = Some(end);
                    result.fin_accepted = true;
                }
            }
        }
        result
    }

    pub fn contiguous_len(&self, sequence: u32) -> usize {
        let Some(start) = self.positions[..self.len]
            .iter()
            .position(|&p| p == sequence)
        else {
            return 0;
        };
        self.positions[start..self.len]
            .iter()
            .enumerate()
            .take_while(|(offset, position)| **position == sequence.wrapping_add(*offset as u32))
            .count()
    }

    pub fn contiguous_end(&self, sequence: u32) -> u32 {
        sequence.wrapping_add(self.contiguous_len(sequence) as u32)
    }

    /// Copy and remove only the contiguous run beginning at `sequence`.
    /// Output exhaustion preserves all remaining bytes and FIN metadata.
    pub fn drain_prefix(&mut self, sequence: u32, output: &mut [u8]) -> usize {
        let count = self.contiguous_len(sequence).min(output.len());
        if count == 0 {
            return 0;
        }
        let start = self.positions[..self.len]
            .iter()
            .position(|&p| p == sequence)
            .unwrap();
        output[..count].copy_from_slice(&self.payload[start..start + count]);
        self.positions.copy_within(start + count..self.len, start);
        self.payload.copy_within(start + count..self.len, start);
        self.len -= count;
        // Scrub vacated storage as well as dropping its ownership metadata.
        self.positions[self.len..self.len + count].fill(0);
        self.payload[self.len..self.len + count].fill(0);
        count
    }

    pub fn fin_ready(&self, sequence: u32) -> bool {
        !self.fin_consumed && self.fin == Some(sequence)
    }

    /// Consume the control position once. Retain the boundary so retransmitted
    /// or conflicting later FIN/data cannot reopen a completed receive stream.
    pub fn consume_fin(&mut self, sequence: u32) -> bool {
        if !self.fin_ready(sequence) {
            return false;
        }
        self.fin_consumed = true;
        true
    }
}

fn before(left: u32, right: u32) -> bool {
    (left.wrapping_sub(right) as i32) < 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arbitrary_gaps_and_overlaps_preserve_first_arrival() {
        let mut queue = TcpReassembly::new();
        queue.insert(1000, 1006, b"gh", false);
        queue.insert(1000, 1002, b"cd", false);
        queue.insert(1000, 1010, b"kl", false);
        assert_eq!(queue.contiguous_end(1000), 1000);
        queue.insert(1000, 1000, b"abXXefYYij", false);
        assert_eq!(queue.contiguous_len(1000), 12);
        let mut output = [0; 12];
        assert_eq!(queue.drain_prefix(1000, &mut output), 12);
        assert_eq!(&output, b"abcdefghijkl");
        assert!(queue.is_empty());
    }

    #[test]
    fn wrap_ack_and_delivery_cursors_are_independent() {
        let mut queue = TcpReassembly::new();
        queue.insert(0xffff_fffc, 1, b"fg", true);
        queue.insert(0xffff_fffc, 0xffff_fffc, b"abcde", false);
        assert_eq!(queue.contiguous_end(0xffff_fffc), 3);
        assert!(queue.fin_ready(3));
        // ACK has advanced while delivery remains at the older wrapped cursor.
        assert_eq!(queue.insert(3, 0xffff_fffe, b"XYZ", false).dropped, 3);
        let mut first = [0; 3];
        assert_eq!(queue.drain_prefix(0xffff_fffc, &mut first), 3);
        assert_eq!(&first, b"abc");
        let mut rest = [0; 8];
        assert_eq!(queue.drain_prefix(0xffff_ffff, &mut rest), 4);
        assert_eq!(&rest[..4], b"defg");
        assert!(queue.consume_fin(3));
        assert!(!queue.consume_fin(3));
        assert!(!queue.insert(4, 4, b"bad", true).fin_accepted);
        assert!(queue.is_empty());
    }

    #[test]
    fn fin_waits_for_gap_and_cannot_replace_payload_or_first_fin() {
        let mut queue = TcpReassembly::new();
        queue.insert(50, 55, b"fg", false);
        assert!(!queue.insert(50, 54, b"", true).fin_accepted);
        assert!(queue.insert(50, 57, b"", true).fin_accepted);
        assert!(!queue.insert(50, 56, b"", true).fin_accepted);
        assert!(!queue.fin_ready(queue.contiguous_end(50)));
        queue.insert(50, 50, b"abcdeXXtail", false);
        assert_eq!(queue.contiguous_end(50), 57);
        let mut output = [0; 10];
        assert_eq!(queue.drain_prefix(50, &mut output), 7);
        assert_eq!(&output[..7], b"abcdefg");
        assert!(queue.fin_ready(57));
    }

    #[test]
    fn capacity_window_and_clear_are_lossless_and_reusable() {
        let mut queue = TcpReassembly::new();
        // Maximum disjoint interval count: all 128 even positions in the window.
        for offset in (0..256).step_by(2) {
            assert_eq!(
                queue
                    .insert(200, 200 + offset, &[offset as u8], false)
                    .accepted,
                1
            );
        }
        assert_eq!(queue.len(), 128);
        assert_eq!(queue.insert(200, 201, b"new", false).accepted, 0);
        assert_eq!(queue.insert(200, 456, b"outside", true).dropped, 7);
        assert_eq!(queue.first_sequence(), Some(200));
        let mut one = [9];
        assert_eq!(queue.drain_prefix(201, &mut one), 0);
        assert_eq!(one, [9]);
        assert_eq!(queue.drain_prefix(200, &mut one), 1);
        assert_eq!(one, [0]);
        assert_eq!(queue.insert(200, 201, b"x", false).accepted, 1);
        assert_eq!(queue.drain_prefix(201, &mut []), 0);
        assert_eq!(queue.len(), 128);
        queue.clear();
        assert!(queue.is_empty());
        assert_eq!(queue.fin_sequence(), None);
        assert!(queue.payload.iter().all(|&p| p == 0));
        assert!(queue.positions.iter().all(|&p| p == 0));
        assert!(queue.insert(900, 900, b"reuse", true).fin_accepted);
        assert_eq!(queue.contiguous_end(900), 905);
    }

    #[test]
    fn old_prefix_and_oversized_suffix_admit_only_window_bytes() {
        let mut queue = TcpReassembly::new();
        let bytes = [7; 600];
        let result = queue.insert(100, 20, &bytes, true);
        assert_eq!(result.accepted, 128);
        assert_eq!(result.dropped, 472);
        assert!(!result.fin_accepted);
        assert_eq!(queue.contiguous_end(100), 228);
        let result = queue.insert(100, 100, b"conflict", false);
        assert_eq!(result.duplicates, 8);
        assert_eq!(result.accepted, 0);
        let mut output = [0; 128];
        assert_eq!(queue.drain_prefix(100, &mut output), 128);
        assert_eq!(output, [7; 128]);
    }
}
