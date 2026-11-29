//! The Rust port of `packages/core/src/quota.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `isQuotaRefusal` (`packages/core/src/quota.ts:17`).
pub fn is_quota_refusal(event: serde_json::Value) -> Result<bool, String> {
    let _ = &event;
    unimplemented!("port `isQuotaRefusal` from packages/core/src/quota.ts")
}

/// Port of `isUnnamedWindow` (`packages/core/src/quota.ts:76`).
pub fn is_unnamed_window(window: String) -> Result<bool, String> {
    let _ = &window;
    unimplemented!("port `isUnnamedWindow` from packages/core/src/quota.ts")
}

/// Port of `quotaResetAt` (`packages/core/src/quota.ts:164`).
pub fn quota_reset_at(resets_at: Option<f64>, now: f64) -> Result<Option<f64>, String> {
    let _ = (&resets_at, &now);
    unimplemented!("port `quotaResetAt` from packages/core/src/quota.ts")
}

/// Port of `describeQuotaReset` (`packages/core/src/quota.ts:225`).
pub fn describe_quota_reset(resets_at: Option<f64>, now: f64) -> Result<String, String> {
    let _ = (&resets_at, &now);
    unimplemented!("port `describeQuotaReset` from packages/core/src/quota.ts")
}

/// Port of `quotaWindowPhrase` (`packages/core/src/quota.ts:260`).
pub fn quota_window_phrase(window: String) -> Result<String, String> {
    let _ = &window;
    unimplemented!("port `quotaWindowPhrase` from packages/core/src/quota.ts")
}

/// Port of `quotaStopReason` (`packages/core/src/quota.ts:288`).
pub fn quota_stop_reason(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `quotaStopReason` from packages/core/src/quota.ts")
}
