//! The retry delays of the failure paths: one policy for every retry the volume-offline work makes (the mount reader's
//! reads, the mount source's registrations, the coordinator's broken roots, the writer's away folder). A failure waits
//! the base delay, and each later failure of the same thing waits twice as long, up to the cap.

use std::time::Duration;

/// Retry delays: the first failure waits `base`, each later one twice as long, never more than `cap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff {
    base: Duration,
    cap: Duration,
}

impl Backoff {
    /// A policy that waits `base` after the first failure, doubling, and never waits more than `cap`.
    pub const fn new(base: Duration, cap: Duration) -> Backoff {
        Backoff { base, cap }
    }

    /// The delay after `failures` failures in a row: none after none, then `base`, doubling, capped. A count too large
    /// for the doubling waits the cap.
    pub fn delay(&self, failures: u32) -> Duration {
        if failures == 0 {
            return Duration::ZERO;
        }
        let shift = (failures - 1).min(31);
        self.base.checked_mul(1 << shift).map_or(self.cap, |delay| delay.min(self.cap))
    }
}

impl Default for Backoff {
    /// The shared policy: 5 seconds after the first failure, doubling, capped at one minute.
    fn default() -> Backoff {
        Backoff::new(Duration::from_secs(5), Duration::from_secs(60))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_policy_doubles_from_five_seconds_to_a_minute() {
        let b = Backoff::default();
        let delays: Vec<u64> = (0..=7).map(|n| b.delay(n).as_secs()).collect();
        assert_eq!(delays, [0, 5, 10, 20, 40, 60, 60, 60]);
    }

    #[test]
    fn a_count_too_large_for_the_doubling_waits_the_cap() {
        let b = Backoff::default();
        assert_eq!(b.delay(u32::MAX), Duration::from_secs(60));
        let slow = Backoff::new(Duration::from_secs(u64::MAX / 4), Duration::from_secs(90));
        assert_eq!(slow.delay(40), Duration::from_secs(90), "the multiplication overflows: the cap");
    }
}
