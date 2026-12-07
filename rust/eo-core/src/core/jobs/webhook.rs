//! Releasing what a webhook burst left waiting (`releaseHeldWebhookEvents`, `jobs/webhook.ts`,
//! EO-332): the second half of the scheduler's tick. Each job's held events are filed oldest
//! first while the job may file — not paused, able to file at all, under its items-per-hour —
//! and each is the item it describes, its payload attached under an engine note.
//!
//! The backend's `receiveWebhook` (a delivery; `jobs:testEvent` is the core's own door since W8
//! LC-2, [`super::test_event`]) writes `held` rows while
//! this reads them and writes `created` and `refused` ones. Each event's read (is it still held,
//! may the job file) and the writes that follow are one `BEGIN IMMEDIATE` transaction here, so a
//! delivery committed between them cannot be filed twice or skipped (rust/CORE.md §2, W1's
//! pairs). The unique index on a created key still stands behind it, as there.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::After;
use super::fire::{self, FireOptions, Overrides, Tx};
use super::rows::{self, Fallible, HeldEvent, Job, NewJobEvent};

const HOUR_MS: f64 = 60.0 * 60.0 * 1000.0;

/// `WEBHOOK_PAYLOAD_NOTE`.
pub const WEBHOOK_PAYLOAD_NOTE: &str = "The webhook payload that created this item is attached.";

/// `MAX_ATTACHMENT_BYTES`: 20 MB.
const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

/// `whyItWaits`: why this job cannot file an event now, or `None`.
pub fn why_it_waits(
    connection: &rusqlite::Connection,
    job: &Job,
    now: f64,
) -> Fallible<Option<String>> {
    if job.paused() {
        return Ok(Some(
            "This job is paused, so its events wait until it is resumed.".to_owned(),
        ));
    }
    if let Some(cannot) = why_it_cannot_file(connection, job)? {
        return Ok(Some(cannot));
    }
    let Some(cap) = job.max_items_per_hour else {
        return Ok(None);
    };
    #[allow(clippy::cast_precision_loss)]
    let filed = rows::fired_since(connection, &job.id, now - HOUR_MS)? as f64;
    let number = |x: f64| crate::ported::js::number(x).to_string();
    Ok((filed >= cap).then(|| {
        format!(
            "This job files at most {} items an hour, and it has filed {} in the last hour.",
            number(cap),
            number(filed)
        )
    }))
}

/// `whyItCannotFile`.
fn why_it_cannot_file(connection: &rusqlite::Connection, job: &Job) -> Fallible<Option<String>> {
    let (Some(_), Some(pipeline_id)) = (&job.template, &job.pipeline_id) else {
        return Ok(Some(
            "This job has no pipeline and template to file work with, so its events wait."
                .to_owned(),
        ));
    };
    let Some(pipeline) = rows::pipeline(connection, pipeline_id)? else {
        return Ok(Some(
            "The pipeline this job files work on no longer exists, so its events wait.".to_owned(),
        ));
    };
    if pipeline.archived {
        return Ok(Some(format!(
            "\"{}\" has been deleted, so its events wait.",
            pipeline.name
        )));
    }
    if pipeline.entry_step_id.is_none() {
        return Ok(Some(format!(
            "\"{}\" has no step for new work to start on, so its events wait.",
            pipeline.name
        )));
    }
    Ok(None)
}

/// `itemFromPayload(mapping, rawBody)`: only what resolves.
pub fn item_from_payload(mapping: &Value, raw_body: &str) -> Overrides {
    let Ok(document) = serde_json::from_str::<Value>(raw_body) else {
        return Overrides::default();
    };
    let document = super::versions::js_key_order(document);
    let text_at = |pointer: &Value| -> Option<String> {
        let pointer = pointer.as_str()?;
        let found =
            core_webhook_rs::port::resolve_json_pointer(document.clone(), pointer.to_owned())
                .ok()?;
        match core_webhook_rs::port::webhook_field_text(found).ok()? {
            Value::String(text) => Some(text),
            _ => None,
        }
    };
    let title = if mapping["title"].is_null() {
        None
    } else {
        text_at(&mapping["title"])
    };
    let body = if mapping["body"].is_null() {
        None
    } else {
        text_at(&mapping["body"])
    };
    let mut spec = Map::new();
    if let Some(fields) = mapping["spec"].as_object() {
        for (field, pointer) in fields {
            let Some(pointer) = pointer.as_str() else {
                continue;
            };
            if let Ok(value) =
                core_webhook_rs::port::resolve_json_pointer(document.clone(), pointer.to_owned())
                && !core_webhook_rs::js::is_undefined(&value)
            {
                spec.insert(field.clone(), value);
            }
        }
    }
    Overrides {
        title: title.filter(|title| !crate::ported::js_trim(title).is_empty()),
        body,
        spec: (!spec.is_empty()).then_some(Value::Object(spec)),
        ..Overrides::default()
    }
}

/// What came of trying to file one held event (`FileResult`), as the release reads it.
#[derive(Debug, PartialEq)]
pub enum Filed {
    /// Filed: the item, whose payload is to be attached once the transaction commits.
    Created { item_id: String },
    /// The pipeline refused this event's item, or the job's repository could not be answered:
    /// recorded as `refused`, and the queue goes on.
    Refused { for_repository: bool },
    /// The job cannot file at all this minute (or a duplicate): the queue waits.
    Stopped,
}

/// One held event, released if the job may file it: `whyItWaits`, then `fileTheItem`, then the
/// `refused` row the release writes for a refusal — one transaction.
pub fn release_one(
    tx: &mut Tx<'_>,
    job: &Job,
    replica: bool,
    held: &HeldEvent,
    told_owner_of_repository: bool,
    entry_verdicts: Option<super::entry::Verdicts>,
) -> Fallible<Filed> {
    let now = tx.now_f64();
    // Still held? A delivery the backend filed meanwhile has released its key.
    let still_held = rows::held_events(tx.connection, &job.id)?
        .iter()
        .any(|event| event.event_key == held.event_key);
    if !still_held {
        return Ok(Filed::Stopped);
    }
    if why_it_waits(tx.connection, job, now)?.is_some() {
        return Ok(Filed::Stopped);
    }
    let quiet =
        told_owner_of_repository && super::item::job_repository(tx.connection, job)?.is_err();
    let empty = serde_json::json!({ "title": null, "body": null, "eventKey": null, "spec": {} });
    let mapping = job
        .trigger
        .get("mapping")
        .filter(|mapping| !mapping.is_null())
        .unwrap_or(&empty);
    let overrides = item_from_payload(mapping, &held.payload);

    tx.connection.execute_batch("SAVEPOINT eo_file_event")?;
    let after_before = tx.after.len();
    let outcome = (|| -> Fallible<Result<Filed, ()>> {
        let fired = fire::fire_job(
            tx,
            job,
            replica,
            &FireOptions {
                due_at: held.received_at,
                fired_at: Some(now),
                overrides,
                quiet,
                entry_verdicts,
            },
        )?;
        if fired.item_id.is_none() && fired.refused_at_entry {
            let reason = fired
                .problem
                .unwrap_or_else(|| "Its pipeline refused it.".to_owned());
            record(tx, job, held, "refused", Some(&reason), None)?;
            return Ok(Ok(Filed::Refused {
                for_repository: false,
            }));
        }
        if fired.item_id.is_none() && fired.refused_for_repository {
            let reason = fired
                .problem
                .unwrap_or_else(|| "EO could not tell which repository to file it on.".to_owned());
            record(tx, job, held, "refused", Some(&reason), None)?;
            return Ok(Ok(Filed::Refused {
                for_repository: true,
            }));
        }
        let Some(item_id) = fired.item_id else {
            // `Unfiled`: nothing of this firing survives, and the `held` row is the record.
            return Ok(Err(()));
        };
        match record(tx, job, held, "created", None, Some(&item_id)) {
            Ok(()) => Ok(Ok(Filed::Created { item_id })),
            // The unique index on a created key: another writer filed it first.
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Ok(Err(()))
            }
            Err(error) => Err(error),
        }
    })();
    match outcome {
        Ok(Ok(filed)) => {
            tx.connection.execute_batch("RELEASE eo_file_event")?;
            Ok(filed)
        }
        Ok(Err(())) => {
            tx.connection
                .execute_batch("ROLLBACK TO eo_file_event; RELEASE eo_file_event")?;
            tx.after.truncate(after_before);
            Ok(Filed::Stopped)
        }
        Err(error) => {
            tx.connection
                .execute_batch("ROLLBACK TO eo_file_event; RELEASE eo_file_event")?;
            tx.after.truncate(after_before);
            Err(error)
        }
    }
}

fn record(
    tx: &mut Tx<'_>,
    job: &Job,
    held: &HeldEvent,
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
            received_at: held.received_at,
            event_key: &held.event_key,
            payload: &held.payload,
            outcome,
            reason,
            item_id,
        },
    )
}

/// A payload stored as `storeImported` stores one: `<root>/files/<id>.json`, written to a
/// `.part` beside it and renamed into place.
pub struct StoredPayload {
    pub id: String,
    pub path: PathBuf,
    pub size: u64,
}

/// `AttachmentStorage.storeImported({ name: "payload.json", mimeType: "application/json", data })`.
pub fn store_payload(root: &Path, id: &str, payload: &str) -> Result<StoredPayload, String> {
    if payload.len() > MAX_ATTACHMENT_BYTES {
        return Err("payload.json is larger than the 20 MB attachment limit.".to_owned());
    }
    let files = root.join("files");
    std::fs::create_dir_all(&files).map_err(|error| error.to_string())?;
    let path = files.join(format!("{id}.json"));
    let partial = files.join(format!("{id}.json.part"));
    let written = (|| -> std::io::Result<u64> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        file.write_all(payload.as_bytes())?;
        drop(file);
        let size = std::fs::metadata(&partial)?.len();
        std::fs::rename(&partial, &path)?;
        Ok(size)
    })();
    match written {
        Ok(size) if usize::try_from(size).ok() == Some(payload.len()) => Ok(StoredPayload {
            id: id.to_owned(),
            path,
            size,
        }),
        Ok(_) => {
            let _ = std::fs::remove_file(&path);
            Err("payload.json failed attachment validation.".to_owned())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            let _ = std::fs::remove_file(&path);
            Err(error.to_string())
        }
    }
}

/// `attachPayload`'s rows, once the file is stored: the engine note, and the attachment on it.
pub fn attach_payload_rows(
    tx: &mut Tx<'_>,
    item_id: &str,
    stored: &StoredPayload,
    attachment_created_at: i64,
) -> Fallible<()> {
    let comment_id = tx.ids.new_id();
    crate::core::store::comments::post_engine_note_in(
        tx.connection,
        &comment_id,
        item_id,
        WEBHOOK_PAYLOAD_NOTE,
        tx.now,
    )?;
    rows::insert_attachment(
        tx.connection,
        &rows::AttachmentRow {
            id: &stored.id,
            item_id,
            comment_id: &comment_id,
            storage_path: &stored.path.to_string_lossy(),
            name: "payload.json",
            mime_type: "application/json",
            size: stored.size,
            created_at: attachment_created_at,
        },
    )?;
    tx.after.push(After::Announce(
        crate::core::bus::Announcement::CommentPosted {
            comment_id,
            stays_here: false,
            ends_run: false,
        },
    ));
    Ok(())
}
