//! `jobs:testEvent` (rust/W8.md LC-2): `sendTestWebhookEventCommand` (`ipc/jobWebhookCommands.ts`)
//! and the door it hands its delivery to, `receiveWebhook` (`jobs/webhook.ts`), answered on the
//! core's actor by the job scheduler that releases what the door holds.
//!
//! **Through the door rather than round it.** The sample is built from the job's own mapping
//! (`sampleWebhookPayload`, a nonce making a second press a second event), signed with the job's
//! own secret (`signWebhook`: HMAC-SHA256 over `webhookSigningString`), and received as a delivery
//! off the socket is: the signature verified, the window checked, the payload read, the event key
//! worked out, then the job's admission (a duplicate, the queue's ceiling, a reason to wait) in the
//! `BEGIN IMMEDIATE` transaction that writes its row. An event that may be filed has the
//! pipeline's module entry rules run outside any transaction, then its admission asked again of
//! the job as it now stands in the transaction that fires it (`fire::fire_job`), as the TypeScript
//! does, a module may run for minutes. A filed item has the payload stored as an attachment under
//! EO's note (`Jobs::attach_payload`), `items:changed` pushed and the supervisor nudged
//! (`notifyStateChange`); every other outcome is said to the job's owner once its row has
//! committed (`ownerSentence`, a held burst once).
//!
//! Registered with `jobs:runNow` where the core owns both `core` and `jobs` (`run_now::register`).
//! Parity: `apps/desktop/src/main/shell/ported.jobsTestEvent.test.ts` records
//! `ported-jobs-test-event.json`, replayed by `apps/shell/tests/ported/jobs_test_event.rs`.

use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::core::bus::Announcement;

use super::fire::{self, FireOptions, Tx};
use super::rows::{self, Fallible, Job, NewJobEvent, one, text};
use super::webhook;
use super::{After, Jobs};

/// `WEBHOOK_SIGNATURE_PREFIX`.
const SIGNATURE_PREFIX: &str = "sha256=";
/// `WEBHOOK_TIMESTAMP_TOLERANCE_MS`: five minutes.
const TIMESTAMP_TOLERANCE_MS: f64 = 5.0 * 60_000.0;
/// `MAX_HELD_EVENTS`.
const MAX_HELD_EVENTS: i64 = 500;
/// `JOB_MESSAGE_SOURCE.webhook`.
const WEBHOOK_SOURCE: &str = "job_webhook";
/// The deduplicated row's reason.
const ALREADY_HAD: &str = "This job has already had this event, so no second item was created.";

/// The answer `jobs:testEvent` gives when nothing was sent.
fn unsent(problem: &str) -> Value {
    json!({ "outcome": null, "itemId": null, "itemKey": null, "problem": problem })
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// `signWebhook(secret, timestamp, rawBody)`.
pub fn sign_webhook(secret: &str, timestamp: f64, raw_body: &str) -> Result<String, String> {
    let signing = core_webhook_rs::port::webhook_signing_string(timestamp, raw_body.to_owned())?;
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes())
        .map_err(|error| error.to_string())?;
    mac.update(signing.as_bytes());
    Ok(format!(
        "{SIGNATURE_PREFIX}{}",
        hex(&mac.finalize().into_bytes())
    ))
}

/// `hashWebhookBody(rawBody)`.
fn hash_body(raw_body: &str) -> String {
    hex(&Sha256::digest(raw_body.as_bytes()))
}

/// `TIMESTAMP_PATTERN`'s reading of the header: one to fifteen digits.
fn read_timestamp(header: Option<&str>) -> Option<f64> {
    let header = header?;
    (!header.is_empty() && header.len() <= 15 && header.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| header.parse::<f64>().ok())
        .flatten()
}

/// One delivery, as the door is handed it (`WebhookDelivery`).
pub struct Delivery<'a> {
    pub path: &'a str,
    pub raw_body: &'a str,
    pub signature: Option<&'a str>,
    pub timestamp: Option<&'a str>,
    pub now: f64,
}

/// An event the door accepted (`AcceptedEvent`).
#[derive(Clone)]
struct Accepted {
    received_at: f64,
    event_key: String,
    payload: String,
}

/// What a recorded row answers (`WebhookAnswer`), and what its owner is owed (`Recorded`).
struct Recorded {
    outcome: Option<String>,
    reason: Option<String>,
    item_id: Option<String>,
    tell: Option<Box<(Job, String)>>,
}

/// `atTheDoor`'s decision.
enum Door {
    Answered(Recorded),
    File(Box<Job>, Accepted),
}

/// `fileTheItem`'s.
enum Filed {
    Answered(Recorded),
    Created(String),
    Refused(String),
    Unfiled(String),
    Duplicate,
}

/// `ownerSentence(db, job, event)`.
fn owner_sentence(
    tx: &Tx<'_>,
    job: &Job,
    outcome: &str,
    reason: Option<&str>,
) -> Fallible<Option<String>> {
    let said = |lead: String| {
        let sentence = format!("{lead} {}", reason.unwrap_or_default());
        crate::ported::js_trim(&sentence).to_owned()
    };
    Ok(match outcome {
        "held" => (held_count(tx, job)? <= 1)
            .then(|| said(format!("An event for \"{}\" is waiting.", job.name))),
        "deduplicated" => Some(format!(
            "\"{}\" had this event already, so nothing new was filed.",
            job.name
        )),
        "malformed" => Some(said(format!(
            "An event arrived for \"{}\" that EO could not read.",
            job.name
        ))),
        "over_cap" => Some(said(format!("An event for \"{}\" was refused.", job.name))),
        _ => None,
    })
}

/// `heldEventCount(db, jobId)`.
fn held_count(tx: &Tx<'_>, job: &Job) -> Fallible<i64> {
    Ok(rows::held_events(tx.connection, &job.id)?.len() as i64)
}

/// `recordJobEvent`, answering the row's id.
fn event_row(
    tx: &mut Tx<'_>,
    job: &Job,
    event: &Accepted,
    outcome: &str,
    reason: Option<&str>,
    item_id: Option<&str>,
) -> Fallible<()> {
    let id = tx.ids.new_id();
    rows::record_job_event(
        tx.connection,
        &id,
        &NewJobEvent {
            job_id: &job.id,
            received_at: event.received_at,
            event_key: &event.event_key,
            payload: &event.payload,
            outcome,
            reason,
            item_id,
        },
    )
}

/// `recordRow(db, job, input)`: the row, and what its owner is owed.
fn record_row(
    tx: &mut Tx<'_>,
    job: &Job,
    event: &Accepted,
    outcome: &str,
    reason: &str,
) -> Fallible<Recorded> {
    event_row(tx, job, event, outcome, Some(reason), None)?;
    let sentence = owner_sentence(tx, job, outcome, Some(reason))?;
    Ok(Recorded {
        outcome: Some(outcome.to_owned()),
        reason: Some(reason.to_owned()),
        item_id: None,
        tell: sentence.map(|sentence| Box::new((job.clone(), sentence))),
    })
}

/// `refused(db, job, now, rawBody, outcome, reason)`: an unverified body is kept as nothing, and
/// never told.
fn refused(
    tx: &mut Tx<'_>,
    job: &Job,
    now: f64,
    raw_body: &str,
    outcome: &str,
    reason: &str,
) -> Fallible<Recorded> {
    let event = Accepted {
        received_at: now,
        event_key: hash_body(raw_body),
        payload: String::new(),
    };
    event_row(tx, job, &event, outcome, Some(reason), None)?;
    Ok(Recorded {
        outcome: Some(outcome.to_owned()),
        reason: Some(reason.to_owned()),
        item_id: None,
        tell: None,
    })
}

/// `admission(db, job, event, now)`: already had, over the queue's ceiling, or held; `None` where
/// it may be filed now.
fn admission(tx: &mut Tx<'_>, job: &Job, event: &Accepted, now: f64) -> Fallible<Option<Recorded>> {
    let accepted = one(
        tx.connection,
        "SELECT id FROM job_events WHERE job_id = ?1 AND event_key = ?2 AND outcome IN ('created', 'held') LIMIT 1",
        &[text(&job.id), text(&event.event_key)],
    )?;
    if accepted.is_some() {
        return record_row(tx, job, event, "deduplicated", ALREADY_HAD).map(Some);
    }
    let wait = match webhook::why_it_waits(tx.connection, job, now)? {
        Some(wait) => Some(wait),
        None => (held_count(tx, job)? > 0)
            .then(|| "Events that arrived before this one are still waiting.".to_owned()),
    };
    let Some(wait) = wait else {
        return Ok(None);
    };
    if held_count(tx, job)? >= MAX_HELD_EVENTS {
        let reason = format!(
            "{wait} It is already holding {MAX_HELD_EVENTS} events, so this one was refused rather than added to them."
        );
        return record_row(tx, job, event, "over_cap", &reason).map(Some);
    }
    record_row(tx, job, event, "held", &wait).map(Some)
}

/// `readPayload(rawBody)`: an object or an array, else the problem.
fn read_payload(raw_body: &str) -> Result<Value, &'static str> {
    match serde_json::from_str::<Value>(raw_body) {
        Err(_) => Err("Its body is not JSON."),
        Ok(parsed @ (Value::Object(_) | Value::Array(_))) => {
            Ok(super::versions::js_key_order(parsed))
        }
        Ok(_) => Err("Its body is not a JSON object or array, so there is nothing in it to map."),
    }
}

/// The job's mapping, or `EMPTY_WEBHOOK_MAPPING`.
fn mapping_of(job: &Job) -> Value {
    job.trigger
        .get("mapping")
        .filter(|mapping| !mapping.is_null())
        .cloned()
        .unwrap_or_else(|| json!({ "title": null, "body": null, "eventKey": null, "spec": {} }))
}

/// `atTheDoor(db, delivery, now)`, inside its transaction.
fn at_the_door(tx: &mut Tx<'_>, delivery: &Delivery<'_>) -> Fallible<Option<Door>> {
    let now = delivery.now;
    // `jobForWebhookPath`: walked, deleted jobs passed over.
    let Some(job) = rows::list_all_jobs(tx.connection)?
        .into_iter()
        .find(|job| job.kind() == "webhook" && job.trigger["path"].as_str() == Some(delivery.path))
    else {
        return Ok(None);
    };
    let secret = job.trigger["secret"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let timestamp = read_timestamp(delivery.timestamp);
    let matches = match (timestamp, delivery.signature) {
        (Some(timestamp), Some(presented)) => sign_webhook(&secret, timestamp, delivery.raw_body)
            .is_ok_and(|expected| expected.as_bytes() == presented.as_bytes()),
        _ => false,
    };
    let Some(timestamp) = timestamp.filter(|_| matches) else {
        return refused(
            tx,
            &job,
            now,
            delivery.raw_body,
            "rejected_signature",
            "Its signature did not match this job's secret.",
        )
        .map(|recorded| Some(Door::Answered(recorded)));
    };
    if (now - timestamp).abs() > TIMESTAMP_TOLERANCE_MS {
        return refused(
            tx,
            &job,
            now,
            delivery.raw_body,
            "rejected_replay",
            "Its timestamp is outside the window EO accepts.",
        )
        .map(|recorded| Some(Door::Answered(recorded)));
    }
    let whole = Accepted {
        received_at: now,
        event_key: hash_body(delivery.raw_body),
        payload: delivery.raw_body.to_owned(),
    };
    let payload = match read_payload(delivery.raw_body) {
        Ok(payload) => payload,
        Err(problem) => {
            return record_row(tx, &job, &whole, "malformed", problem)
                .map(|recorded| Some(Door::Answered(recorded)));
        }
    };
    let mapping = mapping_of(&job);
    let declared = match mapping["eventKey"].as_str() {
        None => None,
        Some(pointer) => {
            let found = core_webhook_rs::port::resolve_json_pointer(payload, pointer.to_owned())
                .map_err(rows::broken)?;
            match core_webhook_rs::port::webhook_field_text(found).map_err(rows::broken)? {
                Value::String(key) => Some(key),
                _ => {
                    let reason = format!(
                        "Its event key is mapped to \"{pointer}\", and this payload has nothing there."
                    );
                    return record_row(tx, &job, &whole, "malformed", &reason)
                        .map(|recorded| Some(Door::Answered(recorded)));
                }
            }
        }
    };
    let accepted = Accepted {
        event_key: declared.unwrap_or(whole.event_key),
        ..whole
    };
    Ok(Some(match admission(tx, &job, &accepted, now)? {
        Some(recorded) => Door::Answered(recorded),
        None => Door::File(Box::new(job), accepted),
    }))
}

impl Jobs {
    /// `said(db, recorded)`: what a recorded row owes its owner, once it has committed.
    fn said(&self, recorded: &Recorded, now: i64) -> Result<(), String> {
        if let Some(told) = &recorded.tell {
            let (job, sentence) = &**told;
            self.write_at(now, |tx| {
                tx.message(job, sentence, WEBHOOK_SOURCE, None, false)
                    .map(|_| ())
            })?;
        }
        Ok(())
    }

    /// `recorded(db, job, input)`: the row in its own transaction, then said.
    fn recorded(
        &self,
        job: &Job,
        event: &Accepted,
        outcome: &str,
        reason: &str,
        now: i64,
    ) -> Result<Recorded, String> {
        let recorded = self.write_at(now, |tx| record_row(tx, job, event, outcome, reason))?;
        self.said(&recorded, now)?;
        Ok(recorded)
    }

    /// `receiveWebhook(db, delivery, deps)`: decided, recorded, and filed where it may be. `None`
    /// where no job owns the path (a 404, with no row to write).
    pub async fn receive_webhook(
        &self,
        delivery: &Delivery<'_>,
    ) -> Result<Option<(Option<String>, Option<String>, Option<String>)>, String> {
        #[allow(clippy::cast_possible_truncation)]
        let now = delivery.now as i64;
        let door = self.write_at(now, |tx| at_the_door(tx, delivery))?;
        let answered =
            |recorded: Recorded| Some((recorded.outcome, recorded.reason, recorded.item_id));
        let (job, accepted) = match door {
            None => return Ok(None),
            Some(Door::Answered(recorded)) => {
                self.said(&recorded, now)?;
                return Ok(answered(recorded));
            }
            Some(Door::File(job, accepted)) => (*job, accepted),
        };
        let overrides = webhook::item_from_payload(&mapping_of(&job), &accepted.payload);
        // The pipeline's module entry rules first (EO-736): the firing below is one transaction,
        // which cannot wait on a module.
        let mut options = FireOptions {
            due_at: accepted.received_at,
            fired_at: Some(delivery.now),
            overrides,
            ..FireOptions::default()
        };
        options.entry_verdicts = Some(self.job_entry_verdicts(&job, &options).await);
        let Some(replica) = self.replica(job.project_id.as_deref()).await else {
            return Err("whether the job's project is the record's could not be asked".into());
        };
        let filed = self.write_at(now, |tx| -> Fallible<Filed> {
            // Read again: the entry rules may have run for minutes, and a pause or a deletion
            // since is the job's own answer now.
            let current = rows::get_job(tx.connection, &job.id)?.unwrap_or_else(|| job.clone());
            if let Some(recorded) = admission(tx, &current, &accepted, delivery.now)? {
                return Ok(Filed::Answered(recorded));
            }
            tx.connection.execute_batch("SAVEPOINT eo_test_event")?;
            let after_before = tx.after.len();
            let outcome = (|| -> Fallible<Filed> {
                let fired = fire::fire_job(tx, &current, replica, &options)?;
                if fired.item_id.is_none() && fired.refused_at_entry {
                    return Ok(Filed::Refused(
                        fired
                            .problem
                            .unwrap_or_else(|| "Its pipeline refused it.".to_owned()),
                    ));
                }
                if fired.item_id.is_none() && fired.refused_for_repository {
                    return Ok(Filed::Refused(fired.problem.unwrap_or_else(|| {
                        "EO could not tell which repository to file it on.".to_owned()
                    })));
                }
                let Some(item_id) = fired.item_id else {
                    return Ok(Filed::Unfiled(fired.problem.unwrap_or_else(|| {
                        "EO could not file an item for it.".to_owned()
                    })));
                };
                match event_row(tx, &job, &accepted, "created", None, Some(&item_id)) {
                    Ok(()) => Ok(Filed::Created(item_id)),
                    // The unique index on a created key: another writer filed it first.
                    Err(rusqlite::Error::SqliteFailure(error, _))
                        if error.code == rusqlite::ErrorCode::ConstraintViolation =>
                    {
                        Ok(Filed::Duplicate)
                    }
                    Err(error) => Err(error),
                }
            })();
            let keep = matches!(outcome, Ok(Filed::Created(_) | Filed::Refused(_)));
            if keep {
                tx.connection.execute_batch("RELEASE eo_test_event")?;
            } else {
                // Nothing of this firing survives, and the row recorded next is its record.
                tx.connection
                    .execute_batch("ROLLBACK TO eo_test_event; RELEASE eo_test_event")?;
                tx.after.truncate(after_before);
            }
            outcome
        })?;
        let recorded = match filed {
            Filed::Answered(recorded) => {
                self.said(&recorded, now)?;
                recorded
            }
            Filed::Created(item_id) => {
                self.attach_payload(&item_id, &accepted.payload);
                Recorded {
                    outcome: Some("created".to_owned()),
                    reason: None,
                    item_id: Some(item_id),
                    tell: None,
                }
            }
            Filed::Duplicate => self.recorded(&job, &accepted, "deduplicated", ALREADY_HAD, now)?,
            // Read and understood, and sending it again files nothing: `fireJob` told the owner.
            Filed::Refused(reason) => self.recorded(&job, &accepted, "refused", &reason, now)?,
            Filed::Unfiled(reason) => self.recorded(&job, &accepted, "held", &reason, now)?,
        };
        Ok(answered(recorded))
    }

    /// `sendTestWebhookEventCommand(db, deps, engine, { jobId })`.
    pub async fn test_event(&self, job_id: &str) -> Result<Value, String> {
        let Some(job) = self.read(|c| rows::get_job(c, job_id))? else {
            return Ok(unsent("That job no longer exists."));
        };
        if job.deleted() {
            return Ok(unsent("That job no longer exists."));
        }
        if job.kind() != "webhook" {
            return Ok(unsent(
                "This job is not triggered by a webhook, so there is nothing to send it.",
            ));
        }
        let sample = core_webhook_rs::port::sample_webhook_payload(
            mapping_of(&job),
            self.deps.ids.new_id(),
        )?;
        let body = serde_json::to_string(&sample).map_err(|error| error.to_string())?;
        #[allow(clippy::cast_precision_loss)]
        let now = self.deps.clock.now_ms() as f64;
        let secret = job.trigger["secret"].as_str().unwrap_or_default();
        let signature = sign_webhook(secret, now, &body)?;
        let timestamp = crate::ported::js::number(now).to_string();
        let answer = self
            .receive_webhook(&Delivery {
                path: job.trigger["path"].as_str().unwrap_or_default(),
                raw_body: &body,
                signature: Some(&signature),
                timestamp: Some(&timestamp),
                now,
            })
            .await?;
        let (outcome, reason, item_id) = answer.unwrap_or((None, None, None));
        let item_key = match &item_id {
            None => None,
            Some(item_id) => {
                // New work on a step, exactly as a delivery off the socket is: the scheduler
                // looks now rather than on its next tick.
                self.apply(vec![
                    After::push("items:changed", json!({ "itemId": item_id })),
                    After::Announce(Announcement::StateChanged { promptly: false }),
                ]);
                self.read(|c| rows::item_state(c, item_id))?
                    .map(|item| item.key)
            }
        };
        Ok(json!({
            "outcome": outcome,
            "itemId": item_id,
            "itemKey": item_key,
            "problem": reason,
        }))
    }
}

/// `jobs:testEvent`'s answer to `payload`, in the `IpcResult` envelope.
pub async fn answer(jobs: std::rc::Rc<Jobs>, payload: Option<Value>) -> Value {
    let job_id = match crate::core::channels::checks::one_string(payload.as_ref(), "jobId") {
        Ok(job_id) => job_id,
        Err(issues) => return crate::ported::refused("jobs:testEvent", issues),
    };
    match jobs.test_event(&job_id).await {
        Ok(data) => crate::ported::ok(data),
        Err(error) => {
            eprintln!("[eo-core] jobs:testEvent could not be answered: {error}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    }
}
