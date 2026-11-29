//! The Rust port of `apps/desktop/src/main/record/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `asRunCommand` (`apps/desktop/src/main/record/runCommand.ts:30`).
pub fn as_run_command(
    run: serde_json::Value,
    id: String,
    updated_at: f64,
) -> Result<serde_json::Value, String> {
    let _ = (&run, &id, &updated_at);
    unimplemented!("port `asRunCommand` from apps/desktop/src/main/record/runCommand.ts")
}

/// Port of `runPatchFrom` (`apps/desktop/src/main/record/runCommand.ts:73`).
pub fn run_patch_from(command: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &command;
    unimplemented!("port `runPatchFrom` from apps/desktop/src/main/record/runCommand.ts")
}

/// Port of `runCommandId` (`apps/desktop/src/main/record/runCommand.ts:118`).
pub fn run_command_id(run_id: serde_json::Value, status: String) -> Result<String, String> {
    let _ = (&run_id, &status);
    unimplemented!("port `runCommandId` from apps/desktop/src/main/record/runCommand.ts")
}
