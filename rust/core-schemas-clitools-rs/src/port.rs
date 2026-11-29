//! The Rust port of `packages/core/src/schemas/cliTools.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `cliToolCommandProblem` (`packages/core/src/schemas/cliTools.ts:101`).
pub fn cli_tool_command_problem(command: String) -> Result<Option<String>, String> {
    let _ = &command;
    unimplemented!("port `cliToolCommandProblem` from packages/core/src/schemas/cliTools.ts")
}

/// Port of `readCliToolDraft` (`packages/core/src/schemas/cliTools.ts:116`).
pub fn read_cli_tool_draft(draft: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &draft;
    unimplemented!("port `readCliToolDraft` from packages/core/src/schemas/cliTools.ts")
}
