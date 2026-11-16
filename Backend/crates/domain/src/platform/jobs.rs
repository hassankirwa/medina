//! Durable job rules: retry policy and failure outcomes.

use std::time::Duration;

/// What happens to a job after its handler fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureOutcome {
    /// Requeue after the given delay.
    Retry { after: Duration },
    /// Attempts exhausted, or the failure is permanent: park for human review.
    DeadLetter,
}

/// Whether a handler failure is worth retrying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Transient,
    Permanent,
}

/// Bounded exponential backoff: `base * 2^(attempt-1)`, capped at `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub base: Duration,
    pub max: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(5),
            max: Duration::from_secs(15 * 60),
        }
    }
}

impl RetryPolicy {
    /// `attempts` is the number of attempts already made, including the one that just failed.
    pub fn outcome(&self, kind: FailureKind, attempts: u32, max_attempts: u32) -> FailureOutcome {
        if kind == FailureKind::Permanent || attempts >= max_attempts {
            return FailureOutcome::DeadLetter;
        }
        let exponent = attempts.saturating_sub(1).min(31);
        let factor = 1u32 << exponent;
        let delay = self
            .base
            .checked_mul(factor)
            .unwrap_or(self.max)
            .min(self.max);
        FailureOutcome::Retry { after: delay }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: RetryPolicy = RetryPolicy {
        base: Duration::from_secs(5),
        max: Duration::from_secs(60),
    };

    #[test]
    fn backoff_doubles_per_attempt() {
        assert_eq!(
            P.outcome(FailureKind::Transient, 1, 5),
            FailureOutcome::Retry {
                after: Duration::from_secs(5)
            }
        );
        assert_eq!(
            P.outcome(FailureKind::Transient, 3, 5),
            FailureOutcome::Retry {
                after: Duration::from_secs(20)
            }
        );
    }

    #[test]
    fn backoff_is_capped() {
        assert_eq!(
            P.outcome(FailureKind::Transient, 4, 100),
            FailureOutcome::Retry {
                after: Duration::from_secs(40)
            }
        );
        assert_eq!(
            P.outcome(FailureKind::Transient, 40, 100),
            FailureOutcome::Retry {
                after: Duration::from_secs(60)
            }
        );
    }

    #[test]
    fn exhausted_attempts_dead_letter() {
        assert_eq!(
            P.outcome(FailureKind::Transient, 5, 5),
            FailureOutcome::DeadLetter
        );
    }

    #[test]
    fn permanent_failures_dead_letter_immediately() {
        assert_eq!(
            P.outcome(FailureKind::Permanent, 1, 5),
            FailureOutcome::DeadLetter
        );
    }
}
