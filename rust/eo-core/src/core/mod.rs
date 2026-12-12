//! `eo-core`: the state the TypeScript backend keeps in memory, moving into Rust one subsystem at
//! a time (rust/CORE.md). W0 builds the skeleton and moves nothing:
//!
//! - [`owns`]: which subsystems Rust owns this launch, decided once in the shell and sent in
//!   `hello.rustOwns` (apps/shell/LINK.md), with the kill switches that return any of them to Node.
//! - [`actor`]: the single-threaded actor that will hold the core's state, and the registry
//!   Node's `call core.<subsystem>.<method>` reaches.
//! - [`clock`] and [`ids`]: `Date.now()` and `uuidv7()`, injected, shared with the ported
//!   writes (`ported::write`); and [`timers`], `setTimeout`, injected the same way.
//! - [`jobs`]: W1, the job scheduler, the watch intake and their module launcher.
//! - [`runtimes`]: W3, the runtime manager: the auth cache, sign-ins, API keys and installs.
//! - [`mcp`]: W4, the MCP hosts: the outside clients' listener and EO's administrative one.
//! - [`bus`]: the write announcements of `db/*Events.ts`, held as `withEventsHeld` holds them,
//!   and forwarded to Node as the link's `effect` while Node still holds the listeners.
//! - [`store`]: W7a, `eo-store`: the repo functions the core calls (`transitionItem`, comments
//!   and mentions, runs and their events, leases, messages, the guardrails), dark until W7's flip.
//! - [`repo`]: W7d S3, the repo functions W7c's ports ask through [`unported`], answered from the
//!   database ([`repo::StoreUnported`]), with `db.transaction`'s boundaries made real.
//! - [`roles`]: W7c, the roles' synchronous functions (what a run leaves in the thread, what a
//!   parked step reads back as its answer, the guards), on the store, dark until W7's flip.
//! - [`memory`] and [`trials`]: W7c, memory's and the trials' synchronous functions, on the store,
//!   asking what is not ported yet through [`unported`], dark until W7's flip.
//! - [`channels`]: W7d S13a, the handlers of the contract channels that name the engine,
//!   answered on the actor once the core owns `core`, dark until the spine wires the supervisor.
//! - [`providers`]: W7d S4, the provider client (`eo-provider-host` as the shell's child, spoken
//!   to over PROTOCOL.md) and what a dispatch prepares (`engine.ts`'s providers, the
//!   `agentAttachments/` writers, the MCP-server and organisation secrets), dark.
//! - [`supervisor`] and [`record`]: W7d S5, the spine — the supervisor's run loop and the record
//!   that is this process (`record/localRecord.ts`), installed when the core owns `core`, dark.
//! - [`quit`]: W8 D1, the shutdown coordinator and the updater's install-on-quit, where no
//!   backend is spawned.
//! - [`host`]: the core without windows (`eo-core-host`), for the scenario harness's
//!   `mixed:<owns>` configuration (rust/CORE.md §3.1, apps/shell/LINK.md "The core host").
//!
//! A module of the shell rather than a crate of its own: everything it touches today is here
//! (the link it forwards over, the ported writes whose clock and ids it shares), and the shell
//! is where CORE.md's end state hosts it. It can become a crate once `eo-store` gives it a
//! database layer that is not the shell's.
//!
//! The lints below hold rule 3: state is borrowed between awaits, never across one.

#![deny(clippy::await_holding_refcell_ref, clippy::await_holding_lock)]

pub mod actor;
pub mod boot;
pub mod bus;
pub mod channels;
pub mod clock;
pub mod door;
pub mod host;
pub mod ids;
pub mod jobs;
pub mod machine;
pub mod mcp;
pub mod memory;
pub mod notifier;
pub mod outbound;
pub mod output_schemas;
pub mod owns;
pub mod providers;
pub mod quit;
pub mod reach;
pub mod record;
pub mod repo;
pub mod roles;
pub mod routes;
pub mod runtimes;
pub mod store;
pub mod supervisor;
pub mod timers;
pub mod trials;
pub mod unported;
pub mod view;

pub use actor::{
    Answer, Busy, Config, Core, CoreHandle, Install, LocalAnswer, Quiet, Subsystem, is_core_method,
    no_such_method, start, start_hosted,
};
pub use bus::{Announcement, Bus, Kind, Relay, Subscription};
pub use clock::{Clock, ManualClock, SystemClock, VirtualClock};
pub use ids::{Ids, Sequential, Uuidv7, uuidv7};
pub use owns::RustOwns;
pub use timers::{Sleep, Timers, TokioTimers, VirtualTime};
