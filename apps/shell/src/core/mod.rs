//! `eo-core`: the state the TypeScript backend keeps in memory, moving into Rust one subsystem at
//! a time (rust/CORE.md). W0 builds the skeleton and moves nothing:
//!
//! - [`owns`]: which subsystems Rust owns this launch, decided once in the shell and sent in
//!   `hello.rustOwns` (LINK.md), with the kill switches that return any of them to Node.
//! - [`actor`]: the single-threaded actor that will hold the core's state, and the registry
//!   Node's `call core.<subsystem>.<method>` reaches.
//! - [`clock`] and [`ids`]: `Date.now()` and `uuidv7()`, injected, shared with the ported
//!   writes (`ported::write`).
//! - [`bus`]: the write announcements of `db/*Events.ts`, held as `withEventsHeld` holds them,
//!   and forwarded to Node as the link's `effect` while Node still holds the listeners.
//!
//! A module of the shell rather than a crate of its own: everything it touches today is here
//! (the link it forwards over, the ported writes whose clock and ids it shares), and the shell
//! is where CORE.md's end state hosts it. It can become a crate once `eo-store` gives it a
//! database layer that is not the shell's.
//!
//! The lints below hold rule 3: state is borrowed between awaits, never across one.

#![deny(clippy::await_holding_refcell_ref, clippy::await_holding_lock)]

pub mod actor;
pub mod bus;
pub mod clock;
pub mod ids;
pub mod owns;

pub use actor::{
    Answer, Config, Core, CoreHandle, Install, LocalAnswer, Subsystem, is_core_method,
    no_such_method, start,
};
pub use bus::{Announcement, Bus, Kind, Relay, Subscription};
pub use clock::{Clock, ManualClock, SystemClock, VirtualClock};
pub use ids::{Ids, Sequential, Uuidv7, uuidv7};
pub use owns::RustOwns;
