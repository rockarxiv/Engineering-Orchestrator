//! The Rust port of `apps/desktop/src/main/packs/developer/repositoryIntelligence/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `invocationsIn` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:574`).
pub fn invocations_in(command: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &command;
    unimplemented!(
        "port `invocationsIn` from apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts"
    )
}

/// Port of `broadSearchInCommand` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:615`).
pub fn broad_search_in_command(
    command: String,
    root: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&command, &root);
    unimplemented!(
        "port `broadSearchInCommand` from apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts"
    )
}

/// Port of `broadSearchIn` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:710`).
pub fn broad_search_in(
    candidate: serde_json::Value,
    root: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&candidate, &root);
    unimplemented!(
        "port `broadSearchIn` from apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts"
    )
}

/// Port of `isIndexToolName` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:195`).
pub fn is_index_tool_name(name: String) -> Result<bool, String> {
    let _ = &name;
    unimplemented!(
        "port `isIndexToolName` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `toolCallKind` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:221`).
pub fn tool_call_kind(name: String, args: serde_json::Value) -> Result<String, String> {
    let _ = (&name, &args);
    unimplemented!(
        "port `toolCallKind` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `isIndexAnswerableSearch` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:243`).
pub fn is_index_answerable_search(name: String, args: serde_json::Value) -> Result<bool, String> {
    let _ = (&name, &args);
    unimplemented!(
        "port `isIndexAnswerableSearch` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `measureRun` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:444`).
pub fn measure_run(run: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &run;
    unimplemented!(
        "port `measureRun` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `measureItem` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:573`).
pub fn measure_item(item: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &item;
    unimplemented!(
        "port `measureItem` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `spreadOf` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:665`).
pub fn spread_of(values: Vec<f64>) -> Result<serde_json::Value, String> {
    let _ = &values;
    unimplemented!(
        "port `spreadOf` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `difference` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:718`).
pub fn difference(
    label: String,
    unit: String,
    on_values: Vec<f64>,
    off_values: Vec<f64>,
) -> Result<serde_json::Value, String> {
    let _ = (&label, &unit, &on_values, &off_values);
    unimplemented!(
        "port `difference` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `compare` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:773`).
pub fn compare(items: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &items;
    unimplemented!(
        "port `compare` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `indexCostOf` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:834`).
pub fn index_cost_of(items: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &items;
    unimplemented!(
        "port `indexCostOf` from apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts"
    )
}

/// Port of `sayable` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/sayable.ts:46`).
pub fn sayable(reason: String, fallback: String) -> Result<String, String> {
    let _ = (&reason, &fallback);
    unimplemented!(
        "port `sayable` from apps/desktop/src/main/packs/developer/repositoryIntelligence/sayable.ts"
    )
}

/// Port of `canTransitionIndex` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts:77`).
pub fn can_transition_index(
    from: serde_json::Value,
    to: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&from, &to);
    unimplemented!(
        "port `canTransitionIndex` from apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts"
    )
}

/// Port of `refuseIndexTransition` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts:90`).
pub fn refuse_index_transition(
    from: serde_json::Value,
    to: serde_json::Value,
) -> Result<String, String> {
    let _ = (&from, &to);
    unimplemented!(
        "port `refuseIndexTransition` from apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts"
    )
}
