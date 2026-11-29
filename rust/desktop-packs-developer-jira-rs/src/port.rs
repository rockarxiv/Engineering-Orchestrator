//! The Rust port of `apps/desktop/src/main/packs/developer/jira/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `authHeader` (`apps/desktop/src/main/packs/developer/jira/client.ts:186`).
pub fn auth_header(connection: serde_json::Value) -> Result<String, String> {
    let _ = &connection;
    unimplemented!("port `authHeader` from apps/desktop/src/main/packs/developer/jira/client.ts")
}

/// Port of `normaliseBaseUrl` (`apps/desktop/src/main/packs/developer/jira/client.ts:195`).
pub fn normalise_base_url(base_url: String) -> Result<String, String> {
    let _ = &base_url;
    unimplemented!(
        "port `normaliseBaseUrl` from apps/desktop/src/main/packs/developer/jira/client.ts"
    )
}

/// Port of `toAdf` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:28`).
pub fn to_adf(text: String) -> Result<serde_json::Value, String> {
    let _ = &text;
    unimplemented!("port `toAdf` from apps/desktop/src/main/packs/developer/jira/cloud.ts")
}

/// Port of `fromAdf` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:51`).
pub fn from_adf(value: serde_json::Value) -> Result<String, String> {
    let _ = &value;
    unimplemented!("port `fromAdf` from apps/desktop/src/main/packs/developer/jira/cloud.ts")
}

/// Port of `toField` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:298`).
pub fn to_field(raw: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &raw;
    unimplemented!("port `toField` from apps/desktop/src/main/packs/developer/jira/cloud.ts")
}

/// Port of `toJiraDescription` (`apps/desktop/src/main/packs/developer/jira/description.ts:23`).
pub fn to_jira_description(item: serde_json::Value) -> Result<String, String> {
    let _ = &item;
    unimplemented!(
        "port `toJiraDescription` from apps/desktop/src/main/packs/developer/jira/description.ts"
    )
}

/// Port of `splitJiraDescription` (`apps/desktop/src/main/packs/developer/jira/description.ts:46`).
pub fn split_jira_description(description: String) -> Result<serde_json::Value, String> {
    let _ = &description;
    unimplemented!(
        "port `splitJiraDescription` from apps/desktop/src/main/packs/developer/jira/description.ts"
    )
}
