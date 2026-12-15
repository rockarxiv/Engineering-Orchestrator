//! What the core asks of the machine: the Platform calls the backend makes over the link
//! (apps/shell/LINK.md, "Backend → shell": `notify`, `setBadgeCount`, `showWindow`, `openCanvas`,
//! `closeCanvas`), made by a subsystem the core owns instead (rust/CORE.md W2: the notifier, the
//! canvas).
//!
//! The shell performs them itself (`shell.rs`); `eo-core-host` hands them to the harness, which
//! plays the windows (apps/shell/LINK.md, "The core host", `perform`). Each is told, never asked: the
//! TypeScript `tell`s every one of these and reads nothing back, so neither does the core.
//!
//! The one the core reads back is a question for the person (`askQuestion`, the quit's "Agents are
//! still working", rust/W8.md D1): [`Machine::ask`], which the shell answers from its dialog and
//! `eo-core-host` hands the harness as a `call` its `reply` answers.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

/// What a Platform call that is read back answers: its value, or why it could not be made.
pub type Asked = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

/// Where the core's Platform calls go.
pub trait Machine: Send + Sync {
    /// One Platform call, by its link method name and arguments, performed when it can be.
    fn perform(&self, method: &str, args: Value);

    /// One Platform call whose answer is read back, as the backend's `link.call` reads it. A
    /// machine with nobody to ask refuses.
    fn ask(&self, method: &str, _args: Value) -> Asked {
        let refused = format!("there is nobody to answer {method}");
        Box::pin(std::future::ready(Err(refused)))
    }
}

/// A machine with nothing to perform on, for a subsystem installed with no windows to show.
pub struct NoMachine;

impl Machine for NoMachine {
    fn perform(&self, _method: &str, _args: Value) {}
}
