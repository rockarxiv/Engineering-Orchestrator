//! The Rust port of `apps/desktop/src/main/mcp/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `agentMcpStdioConfig` (`apps/desktop/src/main/mcp/serviceConfig.ts:109`).
pub fn agent_mcp_stdio_config(server: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &server;
    unimplemented!("port `agentMcpStdioConfig` from apps/desktop/src/main/mcp/serviceConfig.ts")
}

/// Port of `eoMcpStdioConfig` (`apps/desktop/src/main/mcp/serviceConfig.ts:123`).
pub fn eo_mcp_stdio_config(config: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &config;
    unimplemented!("port `eoMcpStdioConfig` from apps/desktop/src/main/mcp/serviceConfig.ts")
}
