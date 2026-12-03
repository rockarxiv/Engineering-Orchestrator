//! The gated ports the remote record, its HTTP client and the drain call (CORE.md rule 6: used,
//! not rewritten), included by path rather than added as crates, as `rust/core-ipc-rs` includes
//! `rust/core-sections-rs`: each is a `port.rs` over `eo_js` and `serde_json` alone, and the
//! shell already has both.
//!
//! - [`server_address`]: `packages/core/src/serverAddress.ts` (`normalizeServerAddress`,
//!   `serverAddressRefusal`), what `managed/serverClient.ts` checks before a socket is opened.
//! - [`ipc`]: `packages/core/src/ipc.ts` (`isMachineChannel`, `notADesktopRefusal`).
//! - [`record_lines`]: `packages/core/src/record.ts`'s sentences (`supersededLine`,
//!   `claimDroppedLine`, `stepRefusalLine`).
//! - [`run_command`]: `record/runCommand.ts` (`asRunCommand`, `runPatchFrom`, `runCommandId`).

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/core-serveraddress-rs/src/port.rs"]
pub mod server_address;

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/core-ipc-rs/src/port.rs"]
pub mod ipc;

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/core-record-rs/src/port.rs"]
pub mod record_lines;

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/desktop-record-rs/src/port.rs"]
pub mod run_command;
