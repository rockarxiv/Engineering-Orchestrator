//! The Rust port of `packages/core/src/skill-write-tools.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `skillToolNotServed` (`packages/core/src/skill-write-tools.ts:40`).
pub fn skill_tool_not_served(tool: String) -> Result<String, String> {
    let _ = &tool;
    unimplemented!("port `skillToolNotServed` from packages/core/src/skill-write-tools.ts")
}
