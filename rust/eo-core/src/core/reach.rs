//! What a ported write asks of the core (`Writer::reach`, rust/W8.md LE-1), where the core is the
//! one to answer it; elsewhere the write is the backend's, handed back whole.
//!
//! - `jobs.placementRefusal` — `refusePlacement` for a job's save, which reads how each backend is
//!   signed in: the job scheduler's (`placement_for_job`), where the core owns the runtimes too.
//! - `jobs.kickWatch` — the watch intake's kick after a watch job is resumed, where the core runs it.
//! - `openExternal` — the person's browser opened on a URL (`platform.openExternal`), for a
//!   connector's sign-in: the machine's, where the core owns the backend's half.
//! - `supervisor.handleRecordMessage` — a press on a message copied from the organisation's record
//!   (`deviceRecord.handleMessage`), sent there by the core's device record, where the core runs
//!   the supervisor that installs it; asked only where no backend was spawned
//!   (`ported::items_writes::register_without_backend`, W8 LF-1).

use std::sync::Arc;

use serde_json::Value;

use super::actor::CoreHandle;
use super::machine::Machine;
use super::owns::{CORE, RustOwns};
use crate::ported::write::Asked;

pub struct CoreReach {
    pub core: CoreHandle,
    pub owns: RustOwns,
    /// Where `openExternal` is performed.
    pub machine: Arc<dyn Machine>,
}

impl crate::ported::write::Reach for CoreReach {
    fn answers(&self, method: &str) -> bool {
        if !self.owns.has(CORE) {
            return false;
        }
        match method {
            "jobs.kickWatch" => self.owns.has(super::jobs::NAME),
            "jobs.placementRefusal" => {
                self.owns.has(super::jobs::NAME) && self.owns.has(super::runtimes::NAME)
            }
            "openExternal" => true,
            "supervisor.handleRecordMessage" => true,
            _ => false,
        }
    }

    fn ask(&self, method: &str, args: Value) -> Asked {
        if method == "openExternal" {
            self.machine.perform("openExternal", args);
            return Box::pin(std::future::ready(Ok(Value::Null)));
        }
        self.core.call(&format!("core.{method}"), args)
    }
}
