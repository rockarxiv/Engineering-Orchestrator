//! The Rust port of `apps/desktop/src/main/packs/developer/forge/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `buildPullRequestTitle` (`apps/desktop/src/main/packs/developer/forge/body.ts:73`).
pub fn build_pull_request_title(facts: serde_json::Value) -> Result<String, String> {
    let _ = &facts;
    unimplemented!(
        "port `buildPullRequestTitle` from apps/desktop/src/main/packs/developer/forge/body.ts"
    )
}

/// Port of `buildPullRequestBody` (`apps/desktop/src/main/packs/developer/forge/body.ts:89`).
pub fn build_pull_request_body(input: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &input;
    unimplemented!(
        "port `buildPullRequestBody` from apps/desktop/src/main/packs/developer/forge/body.ts"
    )
}

/// Port of `normaliseForgeState` (`apps/desktop/src/main/packs/developer/forge/mergeState.ts:107`).
pub fn normalise_forge_state(raw: String) -> Result<Option<String>, String> {
    let _ = &raw;
    unimplemented!(
        "port `normaliseForgeState` from apps/desktop/src/main/packs/developer/forge/mergeState.ts"
    )
}

/// Port of `parseRemoteUrl` (`apps/desktop/src/main/packs/developer/forge/remote.ts:31`).
pub fn parse_remote_url(url: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &url;
    unimplemented!(
        "port `parseRemoteUrl` from apps/desktop/src/main/packs/developer/forge/remote.ts"
    )
}

/// Port of `guessForge` (`apps/desktop/src/main/packs/developer/forge/remote.ts:71`).
pub fn guess_forge(host: String) -> Result<Option<String>, String> {
    let _ = &host;
    unimplemented!("port `guessForge` from apps/desktop/src/main/packs/developer/forge/remote.ts")
}
