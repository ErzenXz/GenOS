//! Pointer-free little-endian spawn request and child startup record, version 1.
pub const VERSION: u64 = 1;
pub const STRINGS: usize = 8;
pub const PAYLOAD: usize = 512;
pub const SIZE: usize = 752;
pub type StringLists<'a> = ([&'a [u8]; STRINGS], [&'a [u8]; STRINGS]);

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserSpawnRequest {
    pub version: u64,
    pub executable: u64,
    pub directory: u64,
    pub stdio: [u64; 3],
    pub mapped_pages: u64,
    pub handles: u64,
    pub startup_bytes: u64,
    pub argument_count: u64,
    pub environment_count: u64,
    pub environment_present: u64,
    pub length: u64,
    pub reserved: u64,
    pub ends: [u64; 16],
    pub payload: [u8; PAYLOAD],
}

impl UserSpawnRequest {
    pub const fn empty() -> Self {
        Self {
            version: VERSION,
            executable: 0,
            directory: 0,
            stdio: [0; 3],
            mapped_pages: 0,
            handles: 0,
            startup_bytes: 0,
            argument_count: 0,
            environment_count: 0,
            environment_present: 0,
            length: 0,
            reserved: 0,
            ends: [0; 16],
            payload: [0; PAYLOAD],
        }
    }

    /// Copy complete byte strings; no borrowed address enters the wire record.
    pub fn set_strings(&mut self, arguments: &[&[u8]], environment: Option<&[&[u8]]>) -> bool {
        let env = environment.unwrap_or(&[]);
        if arguments.len() > STRINGS || env.len() > STRINGS {
            return false;
        }
        let mut next = *self;
        next.payload.fill(0);
        next.ends.fill(0);
        next.argument_count = arguments.len() as u64;
        next.environment_count = env.len() as u64;
        next.environment_present = u64::from(environment.is_some());
        let mut length = 0usize;
        for (index, value) in arguments.iter().chain(env).enumerate() {
            let Some(end) = length
                .checked_add(value.len())
                .and_then(|n| n.checked_add(1))
            else {
                return false;
            };
            if end > PAYLOAD || value.contains(&0) {
                return false;
            }
            next.payload[length..end - 1].copy_from_slice(value);
            next.ends[index] = end as u64;
            length = end;
        }
        next.length = length as u64;
        *self = next;
        true
    }

    /// Reject noncanonical offsets/tails before constructing any borrowed slices.
    pub fn strings(&self) -> Option<StringLists<'_>> {
        if self.version != VERSION
            || self.reserved != 0
            || self.argument_count > 8
            || self.environment_count > 8
            || self.environment_present > 1
            || (self.environment_present == 0 && self.environment_count != 0)
            || self.length > PAYLOAD as u64
        {
            return None;
        }
        let count = (self.argument_count + self.environment_count) as usize;
        let mut values: [&[u8]; 16] = [&[]; 16];
        let mut start = 0;
        for (i, value) in values.iter_mut().enumerate().take(count) {
            let end = usize::try_from(self.ends[i]).ok()?;
            if end <= start
                || end > self.length as usize
                || self.payload[end - 1] != 0
                || self.payload[start..end - 1].contains(&0)
            {
                return None;
            }
            *value = &self.payload[start..end - 1];
            start = end;
        }
        if start != self.length as usize
            || self.ends[count..].iter().any(|n| *n != 0)
            || self.payload[start..].iter().any(|n| *n != 0)
        {
            return None;
        }
        let mut arguments = [&[][..]; STRINGS];
        let mut environment = [&[][..]; STRINGS];
        arguments[..self.argument_count as usize]
            .copy_from_slice(&values[..self.argument_count as usize]);
        environment[..self.environment_count as usize]
            .copy_from_slice(&values[self.argument_count as usize..count]);
        Some((arguments, environment))
    }

    pub fn encode(&self) -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        let head = [
            self.version,
            self.executable,
            self.directory,
            self.stdio[0],
            self.stdio[1],
            self.stdio[2],
            self.mapped_pages,
            self.handles,
            self.startup_bytes,
            self.argument_count,
            self.environment_count,
            self.environment_present,
            self.length,
            self.reserved,
        ];
        for (i, n) in head.iter().chain(self.ends.iter()).enumerate() {
            bytes[i * 8..i * 8 + 8].copy_from_slice(&n.to_le_bytes());
        }
        bytes[240..].copy_from_slice(&self.payload);
        bytes
    }

    pub fn decode(bytes: &[u8; SIZE]) -> Self {
        let word = |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
        let mut record = Self::empty();
        record.version = word(0);
        record.executable = word(1);
        record.directory = word(2);
        record.stdio = [word(3), word(4), word(5)];
        record.mapped_pages = word(6);
        record.handles = word(7);
        record.startup_bytes = word(8);
        record.argument_count = word(9);
        record.environment_count = word(10);
        record.environment_present = word(11);
        record.length = word(12);
        record.reserved = word(13);
        for (i, n) in record.ends.iter_mut().enumerate() {
            *n = word(14 + i);
        }
        record.payload.copy_from_slice(&bytes[240..]);
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_roundtrip_and_atomic_string_exhaustion() {
        assert_eq!(core::mem::size_of::<UserSpawnRequest>(), SIZE);
        let mut request = UserSpawnRequest::empty();
        request.stdio = [1, 2, 3];
        assert!(request.set_strings(&[b"", b"two words", b"\xff"], Some(&[b"K=", b"K=\xfe"])));
        assert_eq!(UserSpawnRequest::decode(&request.encode()), request);
        let (args, env) = request.strings().unwrap();
        assert_eq!(&args[..3], &[&b""[..], &b"two words"[..], &b"\xff"[..]]);
        assert_eq!(&env[..2], &[&b"K="[..], &b"K=\xfe"[..]]);
        let before = request;
        assert!(!request.set_strings(&[&b"x"[..]; 9], None));
        assert!(!request.set_strings(&[&[1; 512]], None));
        assert!(!request.set_strings(&[b"a\0b"], None));
        assert_eq!(request, before);
        assert!(request.set_strings(&[&[1; 511]], None));
        assert_eq!(request.strings().unwrap().0[0].len(), 511);
        assert!(request.set_strings(&[], Some(&[])));
        assert_eq!(request.environment_present, 1);
        assert!(request.set_strings(&[], None));
        assert_eq!(request.environment_present, 0);
    }
    #[test]
    fn malformed_offsets_versions_counts_and_tails_fail_closed() {
        let mut valid = UserSpawnRequest::empty();
        assert!(valid.set_strings(&[b"a"], Some(&[b"K=v"])));
        for case in 0..11 {
            let mut bad = valid;
            match case {
                0 => bad.version += 1,
                1 => bad.reserved = 1,
                2 => bad.argument_count = 9,
                3 => bad.environment_count = 9,
                4 => bad.environment_present = 2,
                5 => bad.environment_present = 0,
                6 => bad.length = u64::MAX,
                7 => bad.ends[0] = u64::MAX,
                8 => bad.ends[1] = 1,
                9 => bad.payload[1] = 1,
                _ => bad.payload[511] = 1,
            }
            assert!(bad.strings().is_none(), "case {case}");
        }
    }
}
