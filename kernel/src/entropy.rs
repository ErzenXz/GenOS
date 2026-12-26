//! Bounded CPU-seeded entropy service. See docs/SECURITY.md for its trust and
//! reseed policy. No clock, address, PID or deterministic fallback is entropy.

use chacha20::{
    rand_core::{Rng, SeedableRng},
    ChaCha20Rng,
};
use zeroize::{Zeroize, Zeroizing};

const RETRIES: usize = 10;
pub const MAX_REQUEST: usize = 256;
const RESEED_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Instruction {
    Rdseed,
    Rdrand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Unsupported,
    Exhausted,
    HealthCheck,
    TooLarge,
    Busy,
}

/// Kernel-only hardware boundary; production uses X86Source. A failed sample
/// must return None regardless of the instruction's destination register.
pub trait Source {
    fn instruction(&self) -> Option<Instruction>;
    fn sample(&mut self, instruction: Instruction) -> Option<u64>;
}

pub struct Entropy {
    rng: Option<ChaCha20Rng>,
    remaining: usize,
    previous: Option<u64>,
    failed_health: bool,
}

impl Entropy {
    pub const fn new() -> Self {
        Self {
            rng: None,
            remaining: 0,
            previous: None,
            failed_health: false,
        }
    }

    /// Errors leave output unchanged. Health failure is latched for this boot;
    /// transient instruction exhaustion drops old state and allows a new seed
    /// on the next request. No bytes are released from an expired generator.
    pub fn fill(&mut self, source: &mut impl Source, output: &mut [u8]) -> Result<(), Error> {
        if output.len() > MAX_REQUEST {
            return Err(Error::TooLarge);
        }
        if self.failed_health {
            return Err(Error::HealthCheck);
        }
        if output.is_empty() {
            return Ok(());
        }
        // Charge complete words because the crate discards subword suffixes.
        let charge = output.len().next_multiple_of(4);
        if self.rng.is_none() || charge > self.remaining {
            self.reseed(source)?;
        }
        self.rng
            .as_mut()
            .expect("seeded generator")
            .fill_bytes(output);
        self.remaining -= charge;
        Ok(())
    }

    fn reseed(&mut self, source: &mut impl Source) -> Result<(), Error> {
        self.rng = None; // zeroize the expired key and buffered output on drop
        self.remaining = 0;
        let instruction = source.instruction().ok_or(Error::Unsupported)?;
        let mut seed = Zeroizing::new([0u8; 32]);
        // Discard the first word on every seed to prime the continuous test.
        self.word(source, instruction)?;
        for chunk in seed.chunks_exact_mut(8) {
            chunk.copy_from_slice(&self.word(source, instruction)?.to_le_bytes());
        }
        self.rng = Some(ChaCha20Rng::from_seed(*seed));
        self.remaining = RESEED_BYTES;
        Ok(())
    }

    fn word(&mut self, source: &mut impl Source, instruction: Instruction) -> Result<u64, Error> {
        let word = (0..RETRIES)
            .find_map(|_| source.sample(instruction))
            .ok_or(Error::Exhausted)?;
        if word == 0 || word == u64::MAX || self.previous == Some(word) {
            self.failed_health = true;
            return Err(Error::HealthCheck);
        }
        self.previous = Some(word);
        Ok(word)
    }
}

impl Default for Entropy {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Entropy {
    fn drop(&mut self) {
        self.previous.zeroize();
    }
}

/// CPUID-gated adapter: instructions are never executed without feature bits.
pub struct X86Source;

#[cfg(target_arch = "x86_64")]
impl Source for X86Source {
    fn instruction(&self) -> Option<Instruction> {
        use core::arch::x86_64::{__cpuid, __cpuid_count};
        // CPUID is available in the admitted x86_64 profile. Leaf 7 is
        // queried only when advertised; no pointers or privileged state change.
        let maximum = __cpuid(0).eax;
        if maximum >= 7 && __cpuid_count(7, 0).ebx & (1 << 18) != 0 {
            Some(Instruction::Rdseed)
        } else if maximum >= 1 && __cpuid(1).ecx & (1 << 30) != 0 {
            Some(Instruction::Rdrand)
        } else {
            None
        }
    }

    fn sample(&mut self, instruction: Instruction) -> Option<u64> {
        if self.instruction() != Some(instruction) {
            return None;
        }
        let mut word = 0;
        // SAFETY: the CPUID check above admits exactly this instruction on the
        // current admitted BSP. Intrinsics return the carry flag; invalid data
        // is never consumed. No memory alias or CPU vector state is involved.
        let valid = unsafe {
            match instruction {
                Instruction::Rdseed => core::arch::x86_64::_rdseed64_step(&mut word),
                Instruction::Rdrand => core::arch::x86_64::_rdrand64_step(&mut word),
            }
        };
        (valid == 1).then_some(word)
    }
}

#[cfg(not(target_arch = "x86_64"))]
impl Source for X86Source {
    fn instruction(&self) -> Option<Instruction> {
        None
    }
    fn sample(&mut self, _: Instruction) -> Option<u64> {
        None
    }
}

static ENTROPY: crate::scoped_cell::ScopedCell<Entropy> =
    crate::scoped_cell::ScopedCell::new(Entropy::new());

/// A fallible word for protocol consumers. No substitution on source failure.
pub fn word() -> Result<u32, Error> {
    let mut bytes = [0; 4];
    fill(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

/// Nonblocking, allocation-free kernel service; synchronous reentry is Busy.
pub fn fill(output: &mut [u8]) -> Result<(), Error> {
    ENTROPY
        .try_with(|entropy| entropy.fill(&mut X86Source, output))
        .map_err(|_| Error::Busy)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Fake {
        instruction: Option<Instruction>,
        words: VecDeque<Option<u64>>,
        calls: usize,
    }

    impl Fake {
        fn good() -> Self {
            Self {
                instruction: Some(Instruction::Rdseed),
                words: (1..=20).map(Some).collect(),
                calls: 0,
            }
        }
    }

    impl Source for Fake {
        fn instruction(&self) -> Option<Instruction> {
            self.instruction
        }
        fn sample(&mut self, instruction: Instruction) -> Option<u64> {
            assert_eq!(Some(instruction), self.instruction);
            self.calls += 1;
            self.words.pop_front().flatten()
        }
    }

    #[test]
    fn missing_instructions_never_produce_output() {
        let mut source = Fake::good();
        source.instruction = None;
        let mut output = [0xa5; 32];
        assert_eq!(
            Entropy::new().fill(&mut source, &mut output),
            Err(Error::Unsupported)
        );
        assert_eq!(output, [0xa5; 32]);
        assert_eq!(source.calls, 0);
    }

    #[test]
    fn rdrand_only_is_supported_and_matches_the_maintained_generator() {
        let mut source = Fake::good();
        source.instruction = Some(Instruction::Rdrand);
        let mut output = [0; 32];
        let mut entropy = Entropy::new();
        entropy.fill(&mut source, &mut output).unwrap();
        let mut seed = [0; 32];
        for (chunk, word) in seed.chunks_exact_mut(8).zip(2u64..=5) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        let mut expected = [0; 32];
        ChaCha20Rng::from_seed(seed).fill_bytes(&mut expected);
        assert_eq!(output, expected);
        entropy.fill(&mut source, &mut expected).unwrap();
        assert_ne!(output, expected);
        assert_eq!(source.calls, 5);
    }

    #[test]
    fn stuck_extreme_and_repeated_words_latch_failure_without_partial_output() {
        for words in [
            [Some(0), Some(2)],
            [Some(u64::MAX), Some(2)],
            [Some(1), Some(1)],
        ] {
            let mut source = Fake::good();
            source.words = words.into_iter().collect();
            let mut entropy = Entropy::new();
            let mut output = [0xa5; 32];
            assert_eq!(
                entropy.fill(&mut source, &mut output),
                Err(Error::HealthCheck)
            );
            assert_eq!(output, [0xa5; 32]);
            assert!(entropy.rng.is_none());
            let calls = source.calls;
            source.words = Fake::good().words;
            assert_eq!(
                entropy.fill(&mut source, &mut output),
                Err(Error::HealthCheck)
            );
            assert_eq!(source.calls, calls);
        }
    }

    #[test]
    fn retries_are_bounded_and_transient_exhaustion_can_recover() {
        let mut source = Fake::good();
        source.words.clear();
        let mut entropy = Entropy::new();
        let mut output = [0xa5; 32];
        assert_eq!(
            entropy.fill(&mut source, &mut output),
            Err(Error::Exhausted)
        );
        assert_eq!(source.calls, RETRIES);
        assert_eq!(output, [0xa5; 32]);
        source.words = Fake::good().words;
        source.words.push_front(None);
        entropy.fill(&mut source, &mut output).unwrap();
        assert_eq!(source.calls, RETRIES + 6);
    }

    #[test]
    fn quota_reseed_failure_drops_old_state_and_checks_across_seed_boundaries() {
        let mut entropy = Entropy::new();
        let mut source = Fake::good();
        let mut output = [0; MAX_REQUEST];
        for _ in 0..RESEED_BYTES / MAX_REQUEST {
            entropy.fill(&mut source, &mut output).unwrap();
        }
        assert_eq!(source.calls, 5);
        source.words.clear();
        output.fill(0xa5);
        assert_eq!(
            entropy.fill(&mut source, &mut output),
            Err(Error::Exhausted)
        );
        assert!(entropy.rng.is_none());
        assert_eq!(entropy.remaining, 0);
        assert_eq!(output, [0xa5; MAX_REQUEST]);
        source.words.push_back(Some(5)); // last word from the expired seed
        assert_eq!(
            entropy.fill(&mut source, &mut output),
            Err(Error::HealthCheck)
        );
    }

    #[test]
    fn successful_reseed_changes_stream_and_request_limit_has_no_side_effect() {
        let mut entropy = Entropy::new();
        let mut source = Fake::good();
        assert_eq!(
            entropy.fill(&mut source, &mut [0; MAX_REQUEST + 1]),
            Err(Error::TooLarge)
        );
        entropy.fill(&mut source, &mut []).unwrap();
        assert_eq!(source.calls, 0);
        let mut first = [0; 32];
        entropy.fill(&mut source, &mut first).unwrap();
        entropy.remaining = 0;
        let mut second = [0; 32];
        entropy.fill(&mut source, &mut second).unwrap();
        assert_ne!(first, second);
        assert_eq!(source.calls, 10);
        assert_eq!(entropy.remaining, RESEED_BYTES - 32);
    }

    #[test]
    fn partial_seed_failure_retires_scratch_and_subword_requests_charge_full_words() {
        let mut entropy = Entropy::new();
        let mut source = Fake::good();
        source.words.truncate(3);
        let mut output = [0xa5; 1];
        assert_eq!(
            entropy.fill(&mut source, &mut output),
            Err(Error::Exhausted)
        );
        assert_eq!(output, [0xa5]);
        assert_eq!(source.calls, 3 + RETRIES);
        assert!(entropy.rng.is_none());
        assert_eq!(entropy.remaining, 0);
        source.words = (4..=8).map(Some).collect();
        entropy.fill(&mut source, &mut output).unwrap();
        assert_eq!(entropy.remaining, RESEED_BYTES - 4);
        entropy.remaining = 3;
        source.words.clear();
        output.fill(0xa5);
        assert_eq!(
            entropy.fill(&mut source, &mut output),
            Err(Error::Exhausted)
        );
        assert_eq!(output, [0xa5]);
        assert!(entropy.rng.is_none());
    }

    #[test]
    fn global_service_refuses_reentry_without_touching_output() {
        ENTROPY
            .try_with(|_| {
                let mut output = [0xa5; 8];
                assert_eq!(fill(&mut output), Err(Error::Busy));
                assert_eq!(output, [0xa5; 8]);
            })
            .unwrap();
    }
}
