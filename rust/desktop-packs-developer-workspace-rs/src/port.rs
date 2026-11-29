//! The Rust port of `apps/desktop/src/main/packs/developer/workspace/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `stacksOn` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:64`).
pub fn stacks_on(
    item: serde_json::Value,
    dependency: serde_json::Value,
    wait: Option<serde_json::Value>,
) -> Result<bool, String> {
    let _ = (&item, &dependency, &wait);
    unimplemented!(
        "port `stacksOn` from apps/desktop/src/main/packs/developer/workspace/stackDecision.ts"
    )
}

/// Port of `resolveStackTarget` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:139`).
pub fn resolve_stack_target(
    item: serde_json::Value,
    dependencies: Vec<serde_json::Value>,
    answer: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&item, &dependencies, &answer);
    unimplemented!(
        "port `resolveStackTarget` from apps/desktop/src/main/packs/developer/workspace/stackDecision.ts"
    )
}

/// Port of `readStackAnswer` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:262`).
pub fn read_stack_answer(
    text: String,
    choices: Vec<serde_json::Value>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&text, &choices);
    unimplemented!(
        "port `readStackAnswer` from apps/desktop/src/main/packs/developer/workspace/stackDecision.ts"
    )
}
