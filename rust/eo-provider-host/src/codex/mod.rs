//! The Codex adapter (`providers/codex.ts` and the files it reaches into), ported: its
//! app-server client (`codexAppServer.ts`, `codexClient.ts`), the turn's options and
//! `mcp_servers` (EO-203), the answer schema, the hook, the skills it writes, the Codex homes,
//! the side calls' lockdown, pricing, models and plan usage — run in the provider host, which
//! Node drives across the link (`rustCodexProvider`, rust/CORE.md W6).

pub mod app_server;
pub mod client;
pub mod events;
pub mod home;
pub mod hook;
pub mod lockdown;
pub mod models;
pub mod options;
pub mod pricing;
pub mod provider;
pub mod pull;
pub mod schema;
pub mod skills;
pub mod suggest;
pub mod translate;
pub mod uuid;
