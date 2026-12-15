//! The bridge's library half: the TypeScript SDK's `Options` translated into the Rust SDK's
//! (`options`), and the CLI's start, stderr and exit as the bridge sees them (`process`).
//!
//! `eo-claude-bridge` (`main.rs`) serves one query over stdio with them (PROTOCOL.md);
//! `rust/eo-provider-host` drives the Rust SDK with them in its own process, so the Claude
//! adapter there hands the CLI exactly what the bridge would (rust/CORE.md, W6).

pub mod options;
pub mod process;
