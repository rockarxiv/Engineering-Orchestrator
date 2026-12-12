//! "Run it now", the offer a skip leaves behind (`answerSkipMessage`, `jobs/answer.ts`, EO-729),
//! answered by the job scheduler where no Node backend is spawned (rust/W8.md LF-2).
//!
//! A person answering a `job_skipped` message with "Run it now" fires the occurrence the message
//! offered (the one whose `offer_comment_id` is the message), with its own `dueAt`, once: an
//! occurrence already fired, a message that is not that job's, or a job deleted since, fires
//! nothing. The firing is [`fire::fire_job`] after the pipeline's module entry rules are judged
//! (`fireJobChecked`, [`Jobs::job_entry_verdicts`]), as Run now fires; a filed item is pushed and
//! the core's supervisor nudged, as Run now does, since nothing else here tells the board.
//!
//! What sets it going is [`skip_answer_hook`], the handler a ported `messages:answer` runs after
//! the press (`Writer::on_message_answered`, `actOnAnswer`), registered for a Node-free launch in
//! `core/host.rs` and the Tauri shell where the core owns `jobs`. A fault is logged, never the
//! answer refused.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::actor::CoreHandle;
use crate::core::bus::Announcement;

use super::fire::{self, FireOptions};
use super::rows::{self, text};
use super::{After, Jobs, NAME};

/// `RUN_NOW_OPTION`.
const RUN_NOW: &str = rows::SKIP_OFFER_OPTIONS[0];

impl Jobs {
    /// `answerSkipMessage(db, message)`: the firing's result (`{ fired, itemId, problem }`), or
    /// `null` for every message that is not a skip's offer answered with yes.
    pub async fn answer_skip(&self, message: &Value) -> Result<Value, String> {
        let field = |key: &str| message.get(key).and_then(Value::as_str);
        if field("source") != Some(rows::source::SKIPPED) {
            return Ok(Value::Null);
        }
        if field("handledHow") != Some("answered") || field("answer") != Some(RUN_NOW) {
            return Ok(Value::Null);
        }
        let message_id = field("id").unwrap_or_default().to_owned();
        let job_id = field("jobId").map(str::to_owned);
        // `occurrenceForOffer(db, message.id)`, and whether that occurrence has fired already
        // (answered on two screens before either refreshed).
        let offered = self.read(|connection| {
            let Some(row) = rows::one(
                connection,
                "SELECT job_id, due_at FROM job_occurrences WHERE offer_comment_id = ?1",
                &[text(&message_id)],
            )?
            else {
                return Ok(None);
            };
            let occurrence_job = rows::as_text(&row[0]).unwrap_or_default();
            #[allow(clippy::cast_precision_loss)]
            let due_at = match &row[1] {
                Sql::Integer(number) => *number as f64,
                Sql::Real(number) => *number,
                _ => return Ok(None),
            };
            if Some(&occurrence_job) != job_id.as_ref() {
                return Ok(None);
            }
            let fired = rows::one(
                connection,
                "SELECT id FROM job_occurrences WHERE (job_id = ?1 AND due_at = ?2 AND status = 'fired')",
                &[text(&occurrence_job), row[1].clone()],
            )?
            .is_some();
            if fired {
                return Ok(None);
            }
            Ok(rows::get_job(connection, &occurrence_job)?.map(|job| (job, due_at)))
        })?;
        let Some((job, due_at)) = offered else {
            return Ok(Value::Null);
        };
        // A deleted job files nothing, and a person who deleted it needs no telling.
        if job.deleted() {
            return Ok(Value::Null);
        }
        let mut options = FireOptions {
            due_at,
            ..FireOptions::default()
        };
        options.entry_verdicts = Some(self.job_entry_verdicts(&job, &options).await);
        let Some(replica) = self.replica(job.project_id.as_deref()).await else {
            return Err("whether the job's project is the record's could not be asked".into());
        };
        let fired = self
            .write(|tx| fire::fire_job(tx, &job, replica, &options))
            .map_err(|error| error.to_string())?;
        if let Some(item_id) = &fired.item_id {
            self.apply(vec![
                After::push("items:changed", json!({ "itemId": item_id })),
                After::Announce(Announcement::StateChanged { promptly: false }),
            ]);
        }
        Ok(json!({
            "fired": fired.item_id.is_some(),
            "itemId": fired.item_id,
            "problem": fired.problem,
        }))
    }
}

/// What answering a `job_skipped` message sets going where no backend is spawned: the answered
/// message handed to `core.jobs.answerSkip` and waited for, so the answer is returned once the
/// occurrence is fired, as `handleMessageHere` returns after `actOnAnswer`. A fault is logged.
pub fn skip_answer_hook(core: CoreHandle) -> crate::ported::write::AnswerHandler {
    Arc::new(move |message: Value| {
        let id = message["id"].as_str().unwrap_or_default().to_owned();
        let call = core.call(
            &format!("core.{NAME}.answerSkip"),
            json!({ "message": message }),
        );
        Box::pin(async move {
            if let Err(error) = call.await {
                eprintln!(
                    "[eo] answering the message {id} did not set off what it offered: {error}"
                );
            }
        })
    })
}
