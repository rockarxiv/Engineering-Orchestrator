//! What the core asks of the machine: the Platform calls the backend makes over the link
//! (apps/shell/LINK.md, "Backend → shell": `notify`, `setBadgeCount`, `showWindow`, `openCanvas`,
//! `closeCanvas`), made by a subsystem the core owns instead (rust/CORE.md W2: the notifier, the
//! canvas).
//!
//! The shell performs them itself (`shell.rs`); `eo-core-host` hands them to the harness, which
//! plays the windows (apps/shell/LINK.md, "The core host", `perform`). Each is told, never asked: the
//! TypeScript `tell`s every one of these and reads nothing back, so neither does the core.

use serde_json::Value;

/// Where the core's Platform calls go.
pub trait Machine: Send + Sync {
    /// One Platform call, by its link method name and arguments, performed when it can be.
    fn perform(&self, method: &str, args: Value);
}

/// A machine with nothing to perform on, for a subsystem installed with no windows to show.
pub struct NoMachine;

impl Machine for NoMachine {
    fn perform(&self, _method: &str, _args: Value) {}
}
