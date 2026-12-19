//! Restart policy decisions and bounded exponential backoff.
//!
//! Pure and deterministic so policy edge cases (never/on-failure/always,
//! retry limits, and operator stop overriding `always`) are unit-tested
//! without spawning processes. The supervisor process loop owns timers and
//! signals; this module only answers "stop or restart after how long?".

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Per-instance restart policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RestartPolicy {
    /// Never restart after the worker exits.
    #[default]
    Never,
    /// Restart after a non-zero exit or signal, not after exit code 0.
    OnFailure,
    /// Restart after any exit unless the supervisor/operator requested stop.
    Always,
}

impl RestartPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::OnFailure => "on-failure",
            Self::Always => "always",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "never" => Some(Self::Never),
            "on-failure" | "on_failure" => Some(Self::OnFailure),
            "always" => Some(Self::Always),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitKind {
    Success,
    Failure,
    Signal,
}

impl ExitKind {
    pub fn from_status(code: Option<i32>, signal: Option<i32>) -> Self {
        if signal.is_some() {
            Self::Signal
        } else if code == Some(0) {
            Self::Success
        } else {
            Self::Failure
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Supervisor shutdown or operator-requested instance stop.
    StopRequested,
    /// The policy says not to restart this exit.
    Policy,
    /// `max_retries` restarts were already used.
    MaxRetries,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Stop { reason: StopReason },
    Restart { attempt: u32, delay: Duration },
}

/// Bounded exponential backoff: `base_ms * 2^(attempt-1)`, capped at
/// `max_backoff_ms`. `attempt` is 1-based (first restart).
pub fn exponential_backoff(base_ms: u64, max_backoff_ms: u64, attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(63);
    let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
    let delay_ms = base_ms.saturating_mul(factor).min(max_backoff_ms);
    Duration::from_millis(delay_ms)
}

/// Decide what to do after one worker exit (or spawn failure).
///
/// `retries_so_far` is the number of restart attempts already scheduled.
/// `max_retries` limits the total number of restart attempts; `None` means
/// unlimited. A requested stop always wins, including over `always`.
pub fn decide(
    policy: RestartPolicy,
    exit: ExitKind,
    stop_requested: bool,
    max_retries: Option<u32>,
    retries_so_far: u32,
    backoff_ms: u64,
    max_backoff_ms: u64,
) -> Decision {
    if stop_requested {
        return Decision::Stop {
            reason: StopReason::StopRequested,
        };
    }
    let should_restart = match policy {
        RestartPolicy::Never => false,
        RestartPolicy::OnFailure => matches!(exit, ExitKind::Failure | ExitKind::Signal),
        RestartPolicy::Always => true,
    };
    if !should_restart {
        return Decision::Stop {
            reason: StopReason::Policy,
        };
    }
    if max_retries.is_some_and(|limit| retries_so_far >= limit) {
        return Decision::Stop {
            reason: StopReason::MaxRetries,
        };
    }
    let attempt = retries_so_far.saturating_add(1);
    Decision::Restart {
        attempt,
        delay: exponential_backoff(backoff_ms, max_backoff_ms, attempt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restart(policy: RestartPolicy, exit: ExitKind) -> Decision {
        decide(policy, exit, false, None, 0, 100, 5000)
    }

    #[test]
    fn never_never_restarts() {
        for exit in [ExitKind::Success, ExitKind::Failure, ExitKind::Signal] {
            assert_eq!(
                restart(RestartPolicy::Never, exit),
                Decision::Stop {
                    reason: StopReason::Policy
                }
            );
        }
    }

    #[test]
    fn on_failure_restarts_only_non_zero_or_signal() {
        assert_eq!(
            restart(RestartPolicy::OnFailure, ExitKind::Success),
            Decision::Stop {
                reason: StopReason::Policy
            }
        );
        for exit in [ExitKind::Failure, ExitKind::Signal] {
            assert_eq!(
                restart(RestartPolicy::OnFailure, exit),
                Decision::Restart {
                    attempt: 1,
                    delay: Duration::from_millis(100)
                }
            );
        }
    }

    #[test]
    fn always_restarts_even_after_clean_exit() {
        assert_eq!(
            restart(RestartPolicy::Always, ExitKind::Success),
            Decision::Restart {
                attempt: 1,
                delay: Duration::from_millis(100)
            }
        );
    }

    #[test]
    fn max_retries_bounds_restart_attempts() {
        let d1 = decide(
            RestartPolicy::OnFailure,
            ExitKind::Failure,
            false,
            Some(2),
            0,
            100,
            5000,
        );
        assert_eq!(
            d1,
            Decision::Restart {
                attempt: 1,
                delay: Duration::from_millis(100)
            }
        );
        let d2 = decide(
            RestartPolicy::OnFailure,
            ExitKind::Failure,
            false,
            Some(2),
            1,
            100,
            5000,
        );
        assert_eq!(
            d2,
            Decision::Restart {
                attempt: 2,
                delay: Duration::from_millis(200)
            }
        );
        let exhausted = decide(
            RestartPolicy::OnFailure,
            ExitKind::Failure,
            false,
            Some(2),
            2,
            100,
            5000,
        );
        assert_eq!(
            exhausted,
            Decision::Stop {
                reason: StopReason::MaxRetries
            }
        );
    }

    #[test]
    fn unlimited_retries_and_bounded_exponential_backoff() {
        assert_eq!(exponential_backoff(100, 350, 1), Duration::from_millis(100));
        assert_eq!(exponential_backoff(100, 350, 2), Duration::from_millis(200));
        assert_eq!(exponential_backoff(100, 350, 3), Duration::from_millis(350));
        assert_eq!(exponential_backoff(100, 350, 4), Duration::from_millis(350));
        assert_eq!(
            exponential_backoff(100, 350, 100),
            Duration::from_millis(350)
        );
        assert_eq!(
            exponential_backoff(100, u64::MAX, 100),
            Duration::from_millis(u64::MAX)
        );
        assert!(matches!(
            decide(
                RestartPolicy::Always,
                ExitKind::Success,
                false,
                None,
                999,
                10,
                20
            ),
            Decision::Restart { attempt: 1000, .. }
        ));
    }

    #[test]
    fn clean_stop_request_overrides_every_policy() {
        for policy in [
            RestartPolicy::Never,
            RestartPolicy::OnFailure,
            RestartPolicy::Always,
        ] {
            for exit in [ExitKind::Success, ExitKind::Failure, ExitKind::Signal] {
                assert_eq!(
                    decide(policy, exit, true, None, 0, 100, 1000),
                    Decision::Stop {
                        reason: StopReason::StopRequested
                    }
                );
            }
        }
    }

    #[test]
    fn exit_kind_distinguishes_code_zero_signal_and_failure() {
        assert_eq!(ExitKind::from_status(Some(0), None), ExitKind::Success);
        assert_eq!(ExitKind::from_status(Some(1), None), ExitKind::Failure);
        assert_eq!(ExitKind::from_status(None, Some(15)), ExitKind::Signal);
        assert_eq!(ExitKind::from_status(None, None), ExitKind::Failure);
        assert_eq!(
            RestartPolicy::parse("ON-FAILURE"),
            Some(RestartPolicy::OnFailure)
        );
        assert_eq!(RestartPolicy::parse("sometimes"), None);
        assert_eq!(RestartPolicy::default().label(), "never");
    }
}
