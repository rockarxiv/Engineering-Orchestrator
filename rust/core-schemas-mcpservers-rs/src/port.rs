//! The Rust port of `packages/core/src/schemas/mcpServers.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `reservedMcpServerName` (`packages/core/src/schemas/mcpServers.ts:141`).
pub fn reserved_mcp_server_name(name: String) -> Result<Option<String>, String> {
    let _ = &name;
    unimplemented!("port `reservedMcpServerName` from packages/core/src/schemas/mcpServers.ts")
}

/// Port of `isDeliverableMcpServer` (`packages/core/src/schemas/mcpServers.ts:193`).
pub fn is_deliverable_mcp_server(server: serde_json::Value) -> Result<bool, String> {
    let _ = &server;
    unimplemented!("port `isDeliverableMcpServer` from packages/core/src/schemas/mcpServers.ts")
}

/// Port of `readMcpServerDraft` (`packages/core/src/schemas/mcpServers.ts:577`).
pub fn read_mcp_server_draft(draft: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &draft;
    unimplemented!("port `readMcpServerDraft` from packages/core/src/schemas/mcpServers.ts")
}
