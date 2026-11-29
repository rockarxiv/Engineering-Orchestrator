//! The Rust port of `packages/core/src/turn-steps.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `turnStepsOf` (`packages/core/src/turn-steps.ts:26`).
pub fn turn_steps_of(events: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let _ = &events;
    unimplemented!("port `turnStepsOf` from packages/core/src/turn-steps.ts")
}

/// Port of `answerArgsOf` (`packages/core/src/turn-steps.ts:112`).
pub fn answer_args_of(events: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &events;
    unimplemented!("port `answerArgsOf` from packages/core/src/turn-steps.ts")
}

/// Port of `isAnswerTool` (`packages/core/src/turn-steps.ts:123`).
pub fn is_answer_tool(name: String) -> Result<bool, String> {
    let _ = &name;
    unimplemented!("port `isAnswerTool` from packages/core/src/turn-steps.ts")
}

/// Port of `toolLabel` (`packages/core/src/turn-steps.ts:137`).
pub fn tool_label(name: String, args: serde_json::Value) -> Result<String, String> {
    let _ = (&name, &args);
    unimplemented!("port `toolLabel` from packages/core/src/turn-steps.ts")
}
