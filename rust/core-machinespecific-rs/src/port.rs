//! The Rust port of `packages/core/src/machineSpecific.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `machineSpecificValues` (`packages/core/src/machineSpecific.ts:139`).
pub fn machine_specific_values(text: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &text;
    unimplemented!("port `machineSpecificValues` from packages/core/src/machineSpecific.ts")
}

/// Port of `codeMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:252`).
pub fn code_machine_specific_warnings(code: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &code;
    unimplemented!("port `codeMachineSpecificWarnings` from packages/core/src/machineSpecific.ts")
}

/// Port of `manifestMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:261`).
pub fn manifest_machine_specific_warnings(
    manifest: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &manifest;
    unimplemented!(
        "port `manifestMachineSpecificWarnings` from packages/core/src/machineSpecific.ts"
    )
}

/// Port of `testCaseMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:273`).
pub fn test_case_machine_specific_warnings(
    test: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &test;
    unimplemented!(
        "port `testCaseMachineSpecificWarnings` from packages/core/src/machineSpecific.ts"
    )
}

/// Port of `moduleMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:283`).
pub fn module_machine_specific_warnings(
    module: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &module;
    unimplemented!("port `moduleMachineSpecificWarnings` from packages/core/src/machineSpecific.ts")
}

/// Port of `pipelineStepMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:304`).
pub fn pipeline_step_machine_specific_warnings(
    step: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &step;
    unimplemented!(
        "port `pipelineStepMachineSpecificWarnings` from packages/core/src/machineSpecific.ts"
    )
}

/// Port of `pipelineMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:326`).
pub fn pipeline_machine_specific_warnings(
    steps: Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &steps;
    unimplemented!(
        "port `pipelineMachineSpecificWarnings` from packages/core/src/machineSpecific.ts"
    )
}

/// Port of `instructionsMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:342`).
pub fn instructions_machine_specific_warnings(
    instructions: String,
    shipped: Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&instructions, &shipped);
    unimplemented!(
        "port `instructionsMachineSpecificWarnings` from packages/core/src/machineSpecific.ts"
    )
}

/// Port of `skillMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:351`).
pub fn skill_machine_specific_warnings(body: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &body;
    unimplemented!("port `skillMachineSpecificWarnings` from packages/core/src/machineSpecific.ts")
}

/// Port of `describeMachineSpecificPlace` (`packages/core/src/machineSpecific.ts:360`).
pub fn describe_machine_specific_place(r#where: serde_json::Value) -> Result<String, String> {
    let _ = &r#where;
    unimplemented!("port `describeMachineSpecificPlace` from packages/core/src/machineSpecific.ts")
}

/// Port of `describeMachineSpecificWarning` (`packages/core/src/machineSpecific.ts:380`).
pub fn describe_machine_specific_warning(warning: serde_json::Value) -> Result<String, String> {
    let _ = &warning;
    unimplemented!(
        "port `describeMachineSpecificWarning` from packages/core/src/machineSpecific.ts"
    )
}
