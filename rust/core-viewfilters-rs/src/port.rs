//! The Rust port of `packages/core/src/viewFilters.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `runStatusKeyOf` (`packages/core/src/viewFilters.ts:53`).
pub fn run_status_key_of(latest_run_status: Option<String>) -> Result<String, String> {
    let _ = &latest_run_status;
    unimplemented!("port `runStatusKeyOf` from packages/core/src/viewFilters.ts")
}

/// Port of `matchesItemFilter` (`packages/core/src/viewFilters.ts:107`).
pub fn matches_item_filter(
    item: serde_json::Value,
    filter: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&item, &filter);
    unimplemented!("port `matchesItemFilter` from packages/core/src/viewFilters.ts")
}

/// Port of `isEmptyItemFilter` (`packages/core/src/viewFilters.ts:140`).
pub fn is_empty_item_filter(filter: serde_json::Value) -> Result<bool, String> {
    let _ = &filter;
    unimplemented!("port `isEmptyItemFilter` from packages/core/src/viewFilters.ts")
}

/// Port of `compareKeys` (`packages/core/src/viewFilters.ts:170`).
pub fn compare_keys(a: String, b: String) -> Result<f64, String> {
    let _ = (&a, &b);
    unimplemented!("port `compareKeys` from packages/core/src/viewFilters.ts")
}

/// Port of `parseItemSort` (`packages/core/src/viewFilters.ts:239`).
pub fn parse_item_sort(sort: Option<String>) -> Result<Option<serde_json::Value>, String> {
    let _ = &sort;
    unimplemented!("port `parseItemSort` from packages/core/src/viewFilters.ts")
}

/// Port of `matchesArchiveFilter` (`packages/core/src/viewFilters.ts:314`).
pub fn matches_archive_filter(
    item: serde_json::Value,
    filter: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&item, &filter);
    unimplemented!("port `matchesArchiveFilter` from packages/core/src/viewFilters.ts")
}

/// Port of `matchesBoardQuery` (`packages/core/src/viewFilters.ts:337`).
pub fn matches_board_query(
    card: serde_json::Value,
    filter: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&card, &filter);
    unimplemented!("port `matchesBoardQuery` from packages/core/src/viewFilters.ts")
}

/// Port of `showsAgentList` (`packages/core/src/viewFilters.ts:362`).
pub fn shows_agent_list(filter: serde_json::Value) -> Result<bool, String> {
    let _ = &filter;
    unimplemented!("port `showsAgentList` from packages/core/src/viewFilters.ts")
}

/// Port of `matchesAgentFilter` (`packages/core/src/viewFilters.ts:385`).
pub fn matches_agent_filter(
    agent: serde_json::Value,
    filter: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&agent, &filter);
    unimplemented!("port `matchesAgentFilter` from packages/core/src/viewFilters.ts")
}

/// Port of `orderAgents` (`packages/core/src/viewFilters.ts:405`).
pub fn order_agents(agents: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let _ = &agents;
    unimplemented!("port `orderAgents` from packages/core/src/viewFilters.ts")
}

/// Port of `matchesInboxFilter` (`packages/core/src/viewFilters.ts:439`).
pub fn matches_inbox_filter(
    item: serde_json::Value,
    filter: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&item, &filter);
    unimplemented!("port `matchesInboxFilter` from packages/core/src/viewFilters.ts")
}

/// Port of `orderInbox` (`packages/core/src/viewFilters.ts:463`).
pub fn order_inbox(items: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let _ = &items;
    unimplemented!("port `orderInbox` from packages/core/src/viewFilters.ts")
}
