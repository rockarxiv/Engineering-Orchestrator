//! `supervisor/attemptLimit.ts`: the attempt limit's stop, in words (ARCHITECTURE.md,
//! "Guardrails"), spelled once so that the trial loop can tell this stop apart from every other.
//!
//! The gated port in `desktop-supervisor-rs` is the one spelling (CORE.md rule 6); this is the
//! core's door to it.

use desktop_supervisor_rs::port;

/// `attemptLimitStop(priorAttempts, action, limit)`.
pub fn attempt_limit_stop(prior_attempts: f64, action: &str, limit: f64) -> String {
    port::attempt_limit_stop(prior_attempts, action.to_owned(), limit).unwrap_or_else(|said| said)
}

/// `isAttemptLimitStop(body)`: whether an escalation is the attempt limit's stop.
pub fn is_attempt_limit_stop(body: &str) -> bool {
    port::is_attempt_limit_stop(body.to_owned()).unwrap_or(false)
}
