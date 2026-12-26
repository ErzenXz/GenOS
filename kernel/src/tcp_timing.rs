//! Integer RFC 6298 estimator for the 100 Hz reference clock.
//!
//! The transport owns sample eligibility (Karn), timer restart and retry limits.
//! The estimator owns only SRTT/RTTVAR, the one-second floor, the sixty-second
//! ceiling, and exponential backoff. Fractions round upward so quantization
//! cannot schedule an earlier retransmission.

pub const MIN_RTO_TICKS: u64 = 100;
pub const MAX_RTO_TICKS: u64 = 60 * MIN_RTO_TICKS;
const SCALE: u128 = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RtoEstimator {
    srtt: u128,
    rttvar: u128,
    sampled: bool,
    rto: u64,
}

impl Default for RtoEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl RtoEstimator {
    pub const fn new() -> Self {
        Self {
            srtt: 0,
            rttvar: 0,
            sampled: false,
            rto: MIN_RTO_TICKS,
        }
    }

    pub const fn rto_ticks(&self) -> u64 {
        self.rto
    }

    /// Record one unambiguous RTT in ticks. Samples from retransmitted flights
    /// must be excluded by the caller. A same-tick ACK has one-tick resolution.
    pub fn sample(&mut self, ticks: u64) -> u64 {
        // u128 holds every u64 tick sample, fixed-point scaling and weighted
        // intermediate without overflow, including an exhausted clock value.
        let measured = u128::from(ticks.max(1)) * SCALE;
        if self.sampled {
            let error = self.srtt.abs_diff(measured);
            self.rttvar = (3 * self.rttvar + error).div_ceil(4);
            self.srtt = (7 * self.srtt + measured).div_ceil(8);
        } else {
            self.srtt = measured;
            self.rttvar = measured / 2;
            self.sampled = true;
        }
        let computed = (self.srtt + (4 * self.rttvar).max(SCALE)).div_ceil(SCALE);
        self.rto = computed.clamp(u128::from(MIN_RTO_TICKS), u128::from(MAX_RTO_TICKS)) as u64;
        self.rto
    }

    /// RFC 6298 section 5.7. Do not manufacture a sample for a lost SYN.
    pub fn after_syn_loss() -> Self {
        Self {
            rto: 3 * MIN_RTO_TICKS,
            ..Self::new()
        }
    }

    pub fn backoff(&mut self) -> u64 {
        self.rto = self.rto.saturating_mul(2).min(MAX_RTO_TICKS);
        self.rto
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimator_initializes_and_uses_old_srtt_for_variance() {
        let mut timer = RtoEstimator::new();
        assert_eq!(timer.rto_ticks(), 100);
        assert_eq!(timer.sample(40), 120);
        assert_eq!(timer.srtt, 40 * SCALE);
        assert_eq!(timer.rttvar, 20 * SCALE);
        assert_eq!(timer.sample(80), 145);
        assert_eq!(timer.srtt, 45 * SCALE);
        assert_eq!(timer.rttvar, 25 * SCALE);
        assert_eq!(timer.sample(10), 151);
        assert_eq!(timer.srtt, 40 * SCALE + 160);
        assert_eq!(timer.rttvar, 27 * SCALE + 128);
    }

    #[test]
    fn floor_granularity_and_rounding_remain_conservative() {
        let mut timer = RtoEstimator::new();
        for _ in 0..1000 {
            assert_eq!(timer.sample(0), MIN_RTO_TICKS);
        }
        assert!(timer.rttvar > 0, "fractional uncertainty is retained");
        let mut timer = RtoEstimator::new();
        assert_eq!(timer.sample(101), 303);
        assert_eq!(timer.sample(102), 254); // 101.125 + 4 * 38.125
    }

    #[test]
    fn backoff_caps_without_overflow_and_fresh_sample_recovers() {
        let mut timer = RtoEstimator::new();
        for expected in [200, 400, 800, 1600, 3200, 6000, 6000] {
            assert_eq!(timer.backoff(), expected);
        }
        assert_eq!(timer.sample(1), 100);
        assert_eq!(timer.sample(u64::MAX), MAX_RTO_TICKS);
        for _ in 0..100 {
            assert_eq!(timer.sample(u64::MAX), MAX_RTO_TICKS);
            assert_eq!(timer.backoff(), MAX_RTO_TICKS);
        }
        assert_eq!(RtoEstimator::new().rto_ticks(), MIN_RTO_TICKS);
    }
}
