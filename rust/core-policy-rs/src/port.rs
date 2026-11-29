//! The Rust port of `packages/core/src/policy.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `backendAllowed` (`packages/core/src/policy.ts:142`).
pub fn backend_allowed(policy: serde_json::Value, provider: String) -> Result<bool, String> {
    let _ = (&policy, &provider);
    unimplemented!("port `backendAllowed` from packages/core/src/policy.ts")
}

/// Port of `disallowedBackendRefusal` (`packages/core/src/policy.ts:166`).
pub fn disallowed_backend_refusal(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `disallowedBackendRefusal` from packages/core/src/policy.ts")
}

/// Port of `bindingRefusal` (`packages/core/src/policy.ts:188`).
pub fn binding_refusal(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `bindingRefusal` from packages/core/src/policy.ts")
}

/// Port of `moneyLabel` (`packages/core/src/policy.ts:218`).
pub fn money_label(cents: f64) -> Result<String, String> {
    let _ = &cents;
    unimplemented!("port `moneyLabel` from packages/core/src/policy.ts")
}

/// Port of `personBudgetLine` (`packages/core/src/policy.ts:245`).
pub fn person_budget_line(budget: serde_json::Value) -> Result<String, String> {
    let _ = &budget;
    unimplemented!("port `personBudgetLine` from packages/core/src/policy.ts")
}

/// Port of `overPersonBudget` (`packages/core/src/policy.ts:250`).
pub fn over_person_budget(budget: serde_json::Value) -> Result<bool, String> {
    let _ = &budget;
    unimplemented!("port `overPersonBudget` from packages/core/src/policy.ts")
}

/// Port of `personBudgetAcross` (`packages/core/src/policy.ts:280`).
pub fn person_budget_across(
    budget_cents: f64,
    readings: Vec<f64>,
) -> Result<serde_json::Value, String> {
    let _ = (&budget_cents, &readings);
    unimplemented!("port `personBudgetAcross` from packages/core/src/policy.ts")
}

/// Port of `personBudgetRefusal` (`packages/core/src/policy.ts:310`).
pub fn person_budget_refusal(budget: serde_json::Value) -> Result<String, String> {
    let _ = &budget;
    unimplemented!("port `personBudgetRefusal` from packages/core/src/policy.ts")
}

/// Port of `managedServerIds` (`packages/core/src/policy.ts:347`).
pub fn managed_server_ids(policy: serde_json::Value) -> Result<Vec<String>, String> {
    let _ = &policy;
    unimplemented!("port `managedServerIds` from packages/core/src/policy.ts")
}

/// Port of `isManagedServer` (`packages/core/src/policy.ts:378`).
pub fn is_managed_server(policy: serde_json::Value, id: String) -> Result<bool, String> {
    let _ = (&policy, &id);
    unimplemented!("port `isManagedServer` from packages/core/src/policy.ts")
}

/// Port of `unavailableServerProblem` (`packages/core/src/policy.ts:397`).
pub fn unavailable_server_problem(name: String) -> Result<String, String> {
    let _ = &name;
    unimplemented!("port `unavailableServerProblem` from packages/core/src/policy.ts")
}

/// Port of `managedServerRefusal` (`packages/core/src/policy.ts:425`).
pub fn managed_server_refusal(name: String) -> Result<String, String> {
    let _ = &name;
    unimplemented!("port `managedServerRefusal` from packages/core/src/policy.ts")
}
