//! `planUsage/poller.ts`'s `startPlanUsageReads` (EO-896), in the core (rust/W8.md C4b): every
//! signed-in backend's plan windows read when the supervisor starts and every five minutes after,
//! into the supervisor's plan usage store, whose changes ring `planUsage:changed` and can lift a
//! backend held at its plan limit (EO-920, [`super::guards`]).
//!
//! Each tick asks the runtime's status first (`core.runtimes.status`, which probes the sign-in as
//! `runtimeStatusWithAuth` does) and reads only a backend that is installed, enabled and signed in
//! (`planUsageRuntimeQualifies`), through the provider host's `planUsage` ask with the Claude key
//! EO holds, as `planUsageReaders` asks it. A read that fails keeps the last reading and is never
//! said anywhere; one read per backend at a time. Each read is marked before anything is asked
//! (`store.mark()`), so an answer cannot overwrite a refusal that arrived meanwhile.
//!
//! The backend starts its own reads only where the core does not own `core`
//! (`startPlanUsage` in `startMain.ts`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use serde_json::{Map, Value, json};

use super::guards::SupervisorGuards;
use super::run_supervisor::Supervisor;

/// `PLAN_USAGE_INTERVAL_MS`.
pub const PLAN_USAGE_INTERVAL_MS: u64 = 5 * 60_000;

/// The backends read, in `planUsageReaders`' order.
const READERS: [&str; 2] = ["claude", "codex"];

struct Reads {
    supervisor: Weak<Supervisor>,
    guards: Weak<SupervisorGuards>,
    /// `reading`: the backends with a read in flight.
    reading: RefCell<Vec<&'static str>>,
    generation: u64,
}

impl Reads {
    /// The supervisor, while the generation these reads were started for still runs.
    fn running(&self) -> Option<Rc<Supervisor>> {
        let supervisor = self.supervisor.upgrade()?;
        let state = supervisor.state.borrow();
        (!state.stopped && state.generation == self.generation).then(|| Rc::clone(&supervisor))
    }

    /// Each backend not already being read, marked before anything is asked.
    fn tick(self: &Rc<Self>) {
        let Some(guards) = self.guards.upgrade() else {
            return;
        };
        for provider in READERS {
            if self.reading.borrow().contains(&provider) {
                continue;
            }
            self.reading.borrow_mut().push(provider);
            let asked_at = guards.plan_usage.mark();
            let me = Rc::clone(self);
            tokio::task::spawn_local(async move {
                me.read(provider, asked_at).await;
                me.reading
                    .borrow_mut()
                    .retain(|reading| *reading != provider);
            });
        }
    }

    /// One read; whatever goes wrong is kept quiet on purpose, and the next tick tries again.
    async fn read(&self, provider: &'static str, asked_at: u64) {
        let Some(supervisor) = self.running() else {
            return;
        };
        let Some(core) = supervisor.core.upgrade() else {
            return;
        };
        let asked = core.call(
            &format!("core.{}.status", crate::core::runtimes::NAME),
            json!({ "provider": provider }),
        );
        drop((core, supervisor));
        let Ok(status) = asked.await else {
            return;
        };
        let runtime = status.get("runtime").cloned().unwrap_or(Value::Null);
        let qualifies = !runtime.is_null()
            && core_planusage_rs::port::plan_usage_runtime_qualifies(Some(runtime.clone()))
                .unwrap_or(false);
        let Some(supervisor) = self.running() else {
            return;
        };
        if !qualifies {
            return;
        }
        let Ok(providers) = supervisor.providers() else {
            return;
        };
        let mut args = Map::new();
        args.insert("backend".into(), json!(provider));
        args.insert(
            "executablePath".into(),
            runtime.get("path").cloned().unwrap_or(Value::Null),
        );
        if provider == "claude"
            && let Some(key) = providers
                .context
                .api_keys
                .as_ref()
                .and_then(|(_, read)| read())
                .filter(|key| !key.is_empty())
        {
            args.insert("apiKey".into(), json!(key));
        }
        let client = providers.context.client.clone();
        drop((providers, supervisor));
        let Ok(answer) = client.ask("planUsage", args).await else {
            return;
        };
        if self.running().is_none() || answer.get("ok") != Some(&Value::Bool(true)) {
            return;
        }
        if let Some(guards) = self.guards.upgrade() {
            guards
                .plan_usage
                .record_read(provider, &answer, Some(asked_at));
        }
    }
}

/// Starts the reads for the supervisor's current run: a tick at once, then one every
/// [`PLAN_USAGE_INTERVAL_MS`] until the supervisor stops.
pub fn start(supervisor: &Rc<Supervisor>, guards: &Rc<SupervisorGuards>) {
    let generation = supervisor.state.borrow().generation;
    let reads = Rc::new(Reads {
        supervisor: Rc::downgrade(supervisor),
        guards: Rc::downgrade(guards),
        reading: RefCell::new(Vec::new()),
        generation,
    });
    if reads.running().is_none() {
        return;
    }
    reads.tick();
    let timers = std::sync::Arc::clone(&supervisor.timers);
    tokio::task::spawn_local(async move {
        loop {
            timers.sleep(PLAN_USAGE_INTERVAL_MS).await;
            if reads.running().is_none() {
                return;
            }
            reads.tick();
        }
    });
}
