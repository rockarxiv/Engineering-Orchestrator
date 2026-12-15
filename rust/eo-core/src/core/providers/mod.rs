//! `providers`: W7d S4 (rust/W7D.md), dark — the provider client, and what a dispatch prepares.
//!
//! - [`client`]: [`client::ProviderHostClient`], the inverse of
//!   `apps/desktop/src/main/providers/rustProvider.ts`. It starts `rust/eo-provider-host` as a
//!   child of the shell — on `eo-process`, with `windowsHide`, the root of an uncontained
//!   [`eo_process::ProcessTree`] so the exit backstop (`kill_all_process_trees_sync`, which
//!   [`eo_process::ExitBackstop`] runs) ends it with EO — and speaks
//!   `rust/eo-provider-host/PROTOCOL.md` to it: providers registered, Claude turns read
//!   (`read`/`over`/`finish`), Codex turns pulled, steers, interrupts, prewarms, side calls, the
//!   one-shot modes, the requests about Codex outside a turn, and the host's asks answered — the
//!   admin bearer from `core::mcp` ([`admin_delivery`]), the nudge (KAN-126), the fence
//!   (EO-926), `uuid`, Codex's reads and the sweep's question.
//! - From `engine.ts` ([`engine`]): `providerForAgent` with its cache, `buildProvider`,
//!   `providerCacheKey`, `dispatchEnvironment`, `readAttachmentEnv`, `runtimePathFor`,
//!   `codexServerSecretReader`, `codexHomePreflight` and `sweepUnusedCodexHomes`.
//! - The `agentAttachments/` writers: [`plugin_directory`] (the Claude tool directory and its
//!   `.mcp.json`), [`server_environment`], [`cli_tools`], [`prompts`] (`skillsPrompt.ts`,
//!   `cliToolsPrompt.ts`, over the gated `desktop-agentattachments-rs`), [`admin_delivery`] and
//!   [`fingerprint`]; and [`secrets`]: `mcp/serverSecrets.ts` and `policy/organisationSecrets.ts`.
//!
//! What the functions here need that is not ported yet is asked as the S1–S3 ports ask it:
//! through [`crate::core::unported::Unported`], by the TypeScript function's name
//! (`resolveAgentAttachments`, `resolveAgentAttachmentsForRun`, the pack's
//! `repositoryIntelligenceFingerprint`, `agentsWithCodexHomes`, `isItemLive`), answered in a
//! replay from its table. What the client's live turns need is a trait whose `Unwired`
//! implementation panics with the function's name ([`seams`]), the live-run seam style
//! rust/W7D.md describes.
//!
//! Invariant 11: the administrative server is delivered only where `adminToolsEnabled` grants
//! it — `allowedTools` naming `eo_admin`, the system agent's — and the check is made in one
//! place ([`admin_delivery::admin_dispatch_for`], [`admin_delivery::admin_delivery_for`]),
//! before any bearer is minted. Invariant 12: both backends' spellings are the host's; the
//! client delivers the nudge in the spelling the host names (`mcp__repo__x` for Claude,
//! `repo/x` for Codex, EO-198), and Codex's `mcp_servers` are written inline by the host from
//! the registration this builds (EO-203).
//!
//! Nothing in production calls any of it yet.

pub mod admin_delivery;
pub mod call_fence;
pub mod cli_tools;
pub mod client;
pub mod demo;
pub mod engine;
pub mod fingerprint;
pub mod paths;
pub mod plugin_directory;
pub mod prompts;
pub mod seams;
pub mod secrets;
pub mod server_environment;

#[cfg(test)]
mod tests;
