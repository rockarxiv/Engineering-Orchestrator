//! `jobs:runNow` (rust/W8.md C3): `runJobNowChecked` and `runJobNowCommand`
//! (`ipc/jobCommands.ts`), answered on the core's actor by the job scheduler's own firing.
//!
//! A person pressing Run now fires the job as the scheduler would, through the same door: the
//! pipeline's module entry rules judged first (`jobEntryVerdicts`, [`Jobs::job_entry_verdicts`])
//! against the press's moment, then [`fire::fire_job`] in one `BEGIN IMMEDIATE` transaction, the
//! one the sweep's read of the newest occurrence is held against (rust/CORE.md §2's pairs). With
//! both on the core there is no longer a second writer: `run-now-races-sweep`'s press and sweep
//! are one actor's turns. A filed item is pushed (`items:changed`) and the core's supervisor
//! nudged (`notifyStateChange`, a `stateChanged` on the bus); a refusal's `failed` occurrence and
//! its message push `messages:changed` as the firing writes them.
//!
//! Registered where the core owns both `core` and `jobs` ([`register`]); everywhere else the
//! press is the backend's. Parity: `apps/desktop/src/main/shell/ported.jobsRunNow.test.ts`
//! records `ported-jobs-run-now.json`, replayed by `apps/shell/tests/ported/jobs_run_now.rs`.

use std::rc::Rc;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::actor::CoreHandle;
use crate::core::bus::Announcement;
use crate::core::owns::{CORE, RustOwns};
use crate::ported::js;
use crate::router::{Answer, Request, Router};

use super::fire::{self, FireOptions};
use super::rows::{self, Fallible, text};
use super::{After, Jobs, NAME};

/// The channels answered here: Run now, and a webhook job's test event (W8 LC-2, [`super::test_event`]).
pub const CHANNELS: [&str; 2] = ["jobs:runNow", "jobs:testEvent"];

/// What `runJobNowCommand` answers when nothing is fired and no occurrence written.
fn not_fired(problem: &str) -> Value {
    json!({ "fired": false, "occurrence": null, "itemId": null, "problem": problem })
}

/// `toOccurrence` of the row written: `JobOccurrenceViewSchema`, in the repo's key order.
fn occurrence_view(connection: &rusqlite::Connection, id: &str) -> Fallible<Option<Value>> {
    let found = rows::one(
        connection,
        "SELECT id, job_id, due_at, fired_at, status, reason, item_id, offer_comment_id \
         FROM job_occurrences WHERE id = ?1",
        &[text(id)],
    )?;
    Ok(found.map(|row| {
        let mut fields = Map::new();
        for (key, value) in [
            "id",
            "jobId",
            "dueAt",
            "firedAt",
            "status",
            "reason",
            "itemId",
            "offerCommentId",
        ]
        .into_iter()
        .zip(row)
        {
            let value = match value {
                Sql::Null | Sql::Blob(_) => Value::Null,
                Sql::Integer(number) => json!(number),
                Sql::Real(number) => js::number(number),
                Sql::Text(text) => Value::String(text),
            };
            fields.insert(key.into(), value);
        }
        Value::Object(fields)
    }))
}

impl Jobs {
    /// `runJobNowChecked(db, engine, { jobId })`: the answer `JobsRunNow` returns, or what threw.
    pub async fn run_now(&self, job_id: &str) -> Result<Value, String> {
        let Some(job) = self.read(|c| rows::get_job(c, job_id))? else {
            return Ok(not_fired("That job no longer exists."));
        };
        // A tombstone is not a job to run; every door a person can press is closed to it.
        if job.deleted() {
            return Ok(not_fired("That job no longer exists."));
        }
        match job.kind() {
            "from-discussion" => {
                return Ok(not_fired(
                    "This job files work when somebody presses Create in its conversation, so there is nothing to run now.",
                ));
            }
            "watch" => {
                return Ok(not_fired(
                    "This job files what its module finds, so there is nothing to run now. Pausing and resuming it checks it at once.",
                ));
            }
            _ => {}
        }
        // The press's moment, and what the pipeline's module entry rules say of the item it
        // would file (EO-736), worked out before the firing, which cannot wait on a module.
        #[allow(clippy::cast_precision_loss)]
        let due_at = self.deps.clock.now_ms() as f64;
        let mut options = FireOptions {
            due_at,
            ..FireOptions::default()
        };
        options.entry_verdicts = Some(self.job_entry_verdicts(&job, &options).await);
        let replica = match self.replica(job.project_id.as_deref()).await {
            Some(replica) => replica,
            None => {
                return Err("whether the job's project is the record's could not be asked".into());
            }
        };
        let (fired, occurrence) = self
            .write(|tx| {
                let fired = fire::fire_job(tx, &job, replica, &options)?;
                let occurrence = match &fired.occurrence_id {
                    Some(id) => occurrence_view(tx.connection, id)?,
                    None => None,
                };
                Ok((fired, occurrence))
            })
            .map_err(|error| error.to_string())?;
        if let Some(item_id) = &fired.item_id {
            // New work on a step: the scheduler looks now rather than on its next tick.
            self.apply(vec![
                After::push("items:changed", json!({ "itemId": item_id })),
                After::Announce(Announcement::StateChanged { promptly: false }),
            ]);
        }
        Ok(json!({
            "fired": fired.item_id.is_some(),
            "occurrence": occurrence.unwrap_or(Value::Null),
            "itemId": fired.item_id,
            "problem": fired.problem,
        }))
    }
}

/// `internal_error`'s envelope, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// `jobs:runNow`'s answer to `payload`, in the `IpcResult` envelope.
pub async fn answer(jobs: Rc<Jobs>, payload: Option<Value>) -> Value {
    let job_id = match crate::core::channels::checks::one_string(payload.as_ref(), "jobId") {
        Ok(job_id) => job_id,
        Err(issues) => return crate::ported::refused(CHANNELS[0], issues),
    };
    match jobs.run_now(&job_id).await {
        Ok(data) => crate::ported::ok(data),
        Err(error) => internal_error(CHANNELS[0], &error),
    }
}

/// `jobs:runNow` on the router, answered on the actor (`core.jobs.answer`), when the core owns
/// both the loop and the job scheduler; the router unchanged otherwise.
pub fn register(router: Router, owns: &RustOwns, core: &CoreHandle) -> Router {
    if !owns.has(CORE) || !owns.has(NAME) {
        return router;
    }
    let mut router = router;
    // `jobs:placement` asks the runtimes how each backend is signed in (W8 LC-2).
    let placement = owns
        .has(crate::core::runtimes::NAME)
        .then_some(super::placement::CHANNEL);
    for channel in CHANNELS.into_iter().chain(placement) {
        let core = core.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            let mut args = Map::new();
            args.insert("channel".into(), Value::String(request.channel.clone()));
            if let Some(payload) = request.payload {
                args.insert("payload".into(), payload);
            }
            let answer = core.call(&format!("core.{NAME}.answer"), Value::Object(args));
            let channel = request.channel;
            Box::pin(async move {
                match answer.await {
                    Ok(answer) => answer,
                    Err(error) => internal_error(&channel, &error),
                }
            })
        });
    }
    router
}
