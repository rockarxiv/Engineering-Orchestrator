//! The Rust port of `apps/desktop/src/main/server/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `rotateSecretsCommand` (`apps/desktop/src/main/server/rotateCommand.ts:68`).
pub fn rotate_secrets_command(
    env: serde_json::Value,
    argv: Vec<String>,
) -> Result<serde_json::Value, String> {
    let _ = (&env, &argv);
    unimplemented!("port `rotateSecretsCommand` from apps/desktop/src/main/server/rotateCommand.ts")
}
