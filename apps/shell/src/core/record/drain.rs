//! `record/drain.ts`: handing this device's work to the record, and taking the record's back
//! (EO-324).
//!
//! One pass, in this order: replay the queue oldest first, and answer each result (applied: the
//! row goes; superseded: the person is told whose move won, never a silent revert; refused: the
//! reason said on the item, invariant 8); ship the runs and their transcripts by `(runId, seq)`;
//! pull what the record has into the replica, then this device's person's messages, then the
//! history of projects only just heard of; then fetch the files the pulled comments named. Push
//! before pull, so a board never flickers backwards on a reconnect. The pass gives up quietly the
//! moment the record stops answering; nothing is dropped for being undeliverable.
//!
//! Everything this device writes for the record's sake goes through the *local* record
//! ([`LocalRecord`]): mirroring what the record decided must not enqueue a command saying this
//! device decided it. What it calls that is not ported yet is asked through
//! [`Unported`](crate::core::unported) by the TypeScript function's name ([`ASKS`]); the
//! attachment store and the callbacks are the caller's ([`AttachmentStore`], [`DrainOptions`]).

use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::gated::{record_lines, run_command};
use super::local_record::LocalRecord;
use super::remote_record::{
    LocalFuture, RecordAnswer, RemoteRecord, entries, field, get, js_text, num, present, reached,
    run_command_of, run_events_command, spread, text_of, truthy,
};
use crate::core::store::{Outcome, Thrown, comments, run_events, runs};
use crate::core::unported::{Deps, is_undefined};

/// The names the drain asks through `Unported`, and who answers each in a live run.
pub const ASKS: &[(&str, &str)] = &[
    (
        "unreadableCommandIds",
        "db/repos/recordCommandsRepo.ts (S12b)",
    ),
    ("itemOfCommand", "db/repos/recordCommandsRepo.ts (S12b)"),
    ("forgetCommands", "db/repos/recordCommandsRepo.ts (S12b)"),
    ("pendingCommands", "db/repos/recordCommandsRepo.ts (S12b)"),
    ("recordSendFailure", "db/repos/recordCommandsRepo.ts (S12b)"),
    ("hasQueuedWatch", "db/repos/recordCommandsRepo.ts (S12b)"),
    ("runsNeedingSync", "core::repo"),
    ("listRunEventsFrom", "db/repos/runEventsRepo.ts (S12b)"),
    ("hasOwnRunEventsAfter", "db/repos/runEventsRepo.ts (S12b)"),
    ("appendSyncedRunEvents", "core::store (S12b names it)"),
    ("markRunSynced", "core::store (S12b names it)"),
    ("runSyncBookmark", "core::store (S12b names it)"),
    ("attributeMirroredRun", "core::store (S12b names it)"),
    ("getSetting", "core::repo"),
    ("setSetting", "core::repo"),
    ("signedInPersonId", "identity/viewer.ts (S12b)"),
    ("isDecision", "record/stepAuthority.ts (S12b)"),
    ("setReplicaAssignee", "db/repos/replicaRepo.ts (S12b)"),
    ("upsertReplicaItem", "db/repos/replicaRepo.ts (S12b)"),
    ("getProject", "core::repo"),
    ("upsertReplicaProject", "db/repos/projectsRepo.ts (S12b)"),
    ("getItemType", "db/repos/itemTypesRepo.ts (S12b)"),
    ("upsertReplicaItemType", "db/repos/itemTypesRepo.ts (S12b)"),
    (
        "upsertReplicaPipeline",
        "db/repos/projectMoveRepo.ts (S12b)",
    ),
    (
        "upsertReplicaProjectAgent",
        "db/repos/projectMoveRepo.ts (S12b)",
    ),
    ("publishSection", "db/repos/publishedSectionsRepo.ts (S12b)"),
    ("applySectionDocument", "managed/configuration.ts (S12b)"),
    ("listPipelines", "core::repo"),
    ("heldByTheRecord", "gallery/templateUpdates.ts (S12b)"),
    ("retireObsoleteHold", "gallery/templateUpdates.ts (S12b)"),
    ("getSkill", "db/repos/skillsRepo.ts (S10b)"),
    ("upsertReplicaSkill", "db/repos/skillsRepo.ts (S10b)"),
    ("holdSkillCopy", "db/repos/skillsRepo.ts (S10b)"),
    ("releaseHeldSkillCopies", "db/repos/skillsRepo.ts (S10b)"),
    ("tellHeldSkillCopies", "skills/heldSkills.ts (S10b)"),
    ("settleMissingStepAgents", "record/stepAgentsHere.ts (S12b)"),
    ("noticeMissingStepAgents", "record/stepAgentsHere.ts (S12b)"),
    ("getAgent", "core::repo"),
    ("recordStampOf", "db/repos/agentsRepo.ts (S12b)"),
    (
        "attachArrivedTools",
        "db/repos/agentAttachmentsRepo.ts (S12b)",
    ),
    (
        "getAgentAttachments",
        "db/repos/agentAttachmentsRepo.ts (S12b)",
    ),
    ("getAttachment", "core::repo"),
    ("attachmentWasRemoved", "db/repos/attachmentsRepo.ts (S12b)"),
    (
        "forgetAttachmentRemoval",
        "db/repos/attachmentsRepo.ts (S12b)",
    ),
    (
        "noteAttachmentRemoved",
        "db/repos/attachmentsRepo.ts (S12b)",
    ),
    ("removeItemAttachment", "db/repos/attachmentsRepo.ts (S12b)"),
    ("insertAttachments", "db/repos/attachmentsRepo.ts (S12b)"),
    ("remember", "db/repos/recordPendingRepo.ts (S12b)"),
    ("rememberLatest", "db/repos/recordPendingRepo.ts (S12b)"),
    ("pending", "db/repos/recordPendingRepo.ts (S12b)"),
    (
        "pendingWithKeyPrefix",
        "db/repos/recordPendingRepo.ts (S12b)",
    ),
    ("settled", "db/repos/recordPendingRepo.ts (S12b)"),
    ("triedAgain", "db/repos/recordPendingRepo.ts (S12b)"),
    (
        "forgetPendingMessagesOf",
        "db/repos/recordPendingRepo.ts (S12b)",
    ),
    ("wantBackfill", "db/repos/recordBackfillsRepo.ts (S12b)"),
    (
        "backfillsOutstanding",
        "db/repos/recordBackfillsRepo.ts (S12b)",
    ),
    ("rememberBackfill", "db/repos/recordBackfillsRepo.ts (S12b)"),
    ("backfillDone", "db/repos/recordBackfillsRepo.ts (S12b)"),
    ("forgetHandledRecordMessages", "core::repo"),
    ("forgetMessagesGoneFromTheRecord", "core::repo"),
    ("upsertReplicaMessage", "core::repo"),
    ("mirrorItemWatch", "db/repos/itemWatchesRepo.ts (S12b)"),
    ("memoryWaitingFor", "record/memoryReplica.ts (S12b)"),
    ("writeArrivedMemory", "db/repos/memoriesRepo.ts (S10a)"),
    ("hasTransition", "core::repo"),
];

/// `CURSOR_KEY`: where the replica has read up to, in each of the record's lists.
const CURSOR_KEY: &str = "record.changesCursors";

/// `MESSAGES_CURSOR_KEY` (EO-726).
const MESSAGES_CURSOR_KEY: &str = "record.messagesCursor";

/// `MESSAGES_CURSOR_KEEPS_HANDLER` (EO-918).
const MESSAGES_CURSOR_KEEPS_HANDLER: i64 = 1;

/// How many pages one pass reads before leaving the rest to the next.
const MAX_PULL_PAGES: usize = 20;

/// How many newly-arrived projects one pass reads the history of.
const MAX_BACKFILL_PROJECTS: i64 = 3;

/// How many files one pass fetches.
const MAX_FILES_PER_PASS: i64 = 5;

/// How many held rows one pass retries, per kind.
const MAX_RETRIES_PER_PASS: i64 = 200;

/// `SOMEONE_ELSE` (`packages/core/src/record.ts`).
const SOMEONE_ELSE: &str = "someone else";

/// The lists of `RecordCursorsSchema`, in its order; `runEvents` is the event cursor.
const CURSOR_LISTS: [&str; 17] = [
    "items",
    "transitions",
    "comments",
    "runs",
    "runEvents",
    "attachments",
    "attachmentRemovals",
    "projects",
    "itemTypes",
    "pipelines",
    "agents",
    "publishedSections",
    "pins",
    "mentions",
    "watches",
    "memories",
    "skills",
];

/// `START`: every list at its beginning.
pub fn start() -> Value {
    let mut out = Map::new();
    for list in CURSOR_LISTS {
        let cursor = if list == "runEvents" {
            json!({ "ts": 0, "runId": "", "seq": -1 })
        } else {
            json!({ "ts": 0, "id": "" })
        };
        out.insert(list.into(), cursor);
    }
    Value::Object(out)
}

/// `z.number().nonnegative().default(0)` and its kin: the value, its default where it is absent,
/// or `None` where it does not parse.
fn number_field(
    value: &Value,
    key: &str,
    default: i64,
    check: impl Fn(f64) -> bool,
) -> Option<Value> {
    match field(value, key) {
        None => Some(json!(default)),
        Some(found) => found.as_f64().filter(|n| check(*n)).map(|_| found.clone()),
    }
}

/// `z.string().default(d)`.
fn string_field(value: &Value, key: &str) -> Option<Value> {
    match field(value, key) {
        None => Some(json!("")),
        Some(found) => found.is_string().then(|| found.clone()),
    }
}

/// `RecordCursorSchema` (`{ ts, id }`), unknown keys stripped.
fn parse_cursor(value: &Value) -> Option<Map<String, Value>> {
    value.as_object()?;
    let mut out = Map::new();
    out.insert("ts".into(), number_field(value, "ts", 0, |n| n >= 0.0)?);
    out.insert("id".into(), string_field(value, "id")?);
    Some(out)
}

/// `RecordEventCursorSchema` (`{ ts, runId, seq }`).
fn parse_event_cursor(value: &Value) -> Option<Value> {
    value.as_object()?;
    Some(json!({
        "ts": number_field(value, "ts", 0, |n| n >= 0.0)?,
        "runId": string_field(value, "runId")?,
        "seq": number_field(value, "seq", -1, |n| n.fract() == 0.0)?,
    }))
}

/// `RecordCursorsSchema.safeParse(value)`: the cursors in the schema's order, each list's default
/// where it is absent, or `None` where any does not parse.
fn parse_cursors(value: &Value) -> Option<Value> {
    value.as_object()?;
    let mut out = Map::new();
    for list in CURSOR_LISTS {
        let parsed = match field(value, list) {
            None if list == "runEvents" => json!({ "ts": 0, "runId": "", "seq": -1 }),
            None => json!({ "ts": 0, "id": "" }),
            Some(found) if list == "runEvents" => parse_event_cursor(found)?,
            Some(found) => Value::Object(parse_cursor(found)?),
        };
        out.insert(list.into(), parsed);
    }
    Some(Value::Object(out))
}

/// `readCursors(db)`: an unreadable value reads as the beginning.
fn read_cursors(deps: Deps<'_>) -> Outcome<Value> {
    let stored = deps.ask("getSetting", vec![json!(CURSOR_KEY), start()])?;
    Ok(parse_cursors(&stored).unwrap_or_else(start))
}

/// `readMessagesCursor(db, deviceId)`: the person's messages cursor, if it was read as this
/// device and by a desktop that keeps who handled each message.
fn read_messages_cursor(deps: Deps<'_>, device_id: &str) -> Outcome<Value> {
    let stored = deps.ask("getSetting", vec![json!(MESSAGES_CURSOR_KEY), Value::Null])?;
    let parsed = parse_cursor(&stored).filter(|_| {
        field(&stored, "deviceId").is_some_and(Value::is_string)
            && field(&stored, "handledBy").and_then(Value::as_f64)
                == Some(MESSAGES_CURSOR_KEEPS_HANDLER as f64)
    });
    Ok(match parsed {
        Some(cursor) if field(&stored, "deviceId") == Some(&json!(device_id)) => {
            Value::Object(cursor)
        }
        _ => json!({ "ts": 0, "id": "" }),
    })
}

/// `RecordAttachmentStore`: this machine's attachment store.
pub trait AttachmentStore {
    /// `storeImported({ name, mimeType, data })`: writes bytes that arrived from somewhere else,
    /// answering the row to insert.
    fn store_imported<'a>(
        &'a self,
        name: &'a Value,
        mime_type: &'a Value,
        data: Vec<u8>,
    ) -> LocalFuture<'a, Outcome<Value>>;
    /// `read(path)`: a file back out, or none.
    fn read<'a>(&'a self, path: &'a Value) -> LocalFuture<'a, Outcome<Option<Vec<u8>>>>;
    /// `removeManaged?(attachment)`: deletes a removed item file's bytes (EO-702); none where the
    /// store has no such method.
    fn remove_managed<'a>(&'a self, attachment: &'a Value) -> Option<LocalFuture<'a, Outcome<()>>>;
}

/// `DrainOptions`, less the database (the pass is handed its `Deps`).
pub struct DrainOptions<'a> {
    /// The record, over the wire. Its `ask` is what marks the link online or offline.
    pub record: &'a RemoteRecord,
    /// The replica's writer: deliberately the local record, never the remote one.
    pub local: &'a LocalRecord,
    pub device_id: &'a str,
    /// How many commands to send in one request (200).
    pub batch_size: Option<i64>,
    /// How many rows a pull asks for at a time (500).
    pub pull_page_size: Option<i64>,
    /// This machine's attachment store; none, and a file command is dropped and nothing fetched.
    pub attachments: Option<&'a dyn AttachmentStore>,
    /// Called when anything changed.
    pub on_change: Option<&'a dyn Fn()>,
    /// Called when a pull brought lines for a run.
    pub on_run_events: Option<&'a dyn Fn(&str)>,
    /// Replay the queue and stop there (EO-456).
    pub queue_only: bool,
}

impl DrainOptions<'_> {
    fn changed(&self) {
        if let Some(changed) = self.on_change {
            changed();
        }
    }

    fn pull_page_size(&self) -> i64 {
        self.pull_page_size.unwrap_or(500)
    }
}

/// `DrainResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainResult {
    pub sent: i64,
    pub superseded: i64,
    pub refused: i64,
    pub run_events: i64,
    pub pulled: i64,
    pub files: i64,
    pub offline: bool,
}

impl DrainResult {
    pub fn to_json(&self) -> Value {
        json!({
            "sent": self.sent,
            "superseded": self.superseded,
            "refused": self.refused,
            "runEvents": self.run_events,
            "pulled": self.pulled,
            "files": self.files,
            "offline": self.offline,
        })
    }
}

fn ask(deps: Deps<'_>, function: &str, args: Vec<Value>) -> Outcome<Value> {
    deps.ask(function, args)
}

/// Whether an unported answer is `undefined`.
fn missing(value: &Value) -> bool {
    is_undefined(value)
}

/// `drainToRecord(options)`: one pass.
pub async fn drain_to_record(deps: Deps<'_>, options: &DrainOptions<'_>) -> Outcome<DrainResult> {
    let batch_size = options.batch_size.unwrap_or(200);
    let pull_page_size = options.pull_page_size();
    let mut result = DrainResult::default();
    if !options.record.linked() {
        return Ok(result);
    }
    let mut changed = false;

    // A command written by a version of EO this one can no longer read: dropped, and said
    // (invariant 8).
    for id in entries(Some(&ask(deps, "unreadableCommandIds", Vec::new())?)) {
        let item_id = ask(deps, "itemOfCommand", vec![id.clone()])?;
        if !item_id.is_null() {
            options.local.post_comment(
                deps.store,
                &json!({
                    "itemId": item_id,
                    "author": { "type": "engine" },
                    "body": "EO had a change for this waiting to reach your organisation's record, and can no longer read it — it was written by a different version of EO. It has been dropped rather than sent as something it might not be. If this item is not where you expect it, move it again.",
                    // About this machine's own queue, so it stays on it.
                    "staysHere": true,
                }),
            )?;
        }
        ask(deps, "forgetCommands", vec![json!([id])])?;
        result.refused += 1;
        changed = true;
    }

    // ── 1 & 2: the queue, and what the record said about it ───────────
    loop {
        let batch = next_batch(deps, batch_size)?;
        if batch.is_empty() {
            break;
        }
        let loaded = with_file_bytes(deps, options, &batch).await?;
        if !loaded.dropped.is_empty() {
            ask(deps, "forgetCommands", vec![json!(loaded.dropped)])?;
            result.refused += loaded.dropped.len() as i64;
            changed = true;
        }
        if loaded.commands.is_empty() {
            continue;
        }
        let answer = options
            .record
            .ask(
                deps,
                "record:apply",
                json!({ "deviceId": options.device_id, "commands": loaded.commands }),
            )
            .await?;
        let data = match answer {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed {
                unreachable,
                problem,
            } => {
                let ids: Vec<Value> = batch.iter().map(|entry| get(entry, "id")).collect();
                ask(deps, "recordSendFailure", vec![json!(ids), json!(problem)])?;
                result.offline = unreachable;
                if changed {
                    options.changed();
                }
                return Ok(result);
            }
        };
        let results = entries(field(&data, "results"));
        let mut settled = Vec::new();
        for entry in &loaded.sent {
            let id = get(&get(entry, "command"), "id");
            // `new Map(results.map(one => [one.id, one]))`: the last answer for an id wins. A
            // command the record did not mention is left where it is.
            let Some(said) = results.iter().rev().find(|one| get(one, "id") == id) else {
                continue;
            };
            settle(deps, options, entry, said, &mut result).await?;
            settled.push(get(entry, "id"));
            changed = true;
        }
        let none = settled.is_empty();
        ask(deps, "forgetCommands", vec![Value::Array(settled)])?;
        // A batch in which the record answered nothing at all would loop forever on the same rows.
        if none {
            break;
        }
    }

    if options.queue_only {
        if changed {
            options.changed();
        }
        return Ok(result);
    }

    // ── 3: the runs, and their transcripts ────────────────────────────
    for backlog in entries(Some(&ask(deps, "runsNeedingSync", Vec::new())?)) {
        let run = get(&backlog, "run");
        let run_id = text_of(&run, "id");
        let highest = num(&run_events::highest_run_event_seq(deps.store, &run_id)?);
        let synced = num(&get(&backlog, "syncedSeq"));
        let events = entries(Some(&ask(
            deps,
            "listRunEventsFrom",
            vec![
                get(&run, "id"),
                eo_js::number_value(synced + 1.0),
                json!(500),
            ],
        )?));
        let mut commands = vec![run_command_of(&run)?];
        if !events.is_empty() {
            commands.push(run_events_command(&run, synced, &events));
        }
        let answer = options
            .record
            .ask(
                deps,
                "record:apply",
                json!({ "deviceId": options.device_id, "commands": commands }),
            )
            .await?;
        let data = match answer {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed { unreachable, .. } => {
                result.offline = unreachable;
                if changed {
                    options.changed();
                }
                return Ok(result);
            }
        };
        // Both halves, or neither.
        if entries(field(&data, "results"))
            .iter()
            .any(|one| !truthy(&get(one, "applied")))
        {
            continue;
        }
        let reached = reached(synced, &events);
        ask(
            deps,
            "markRunSynced",
            vec![
                get(&run, "id"),
                eo_js::number_value(reached),
                get(&run, "status"),
            ],
        )?;
        result.run_events += events.len() as i64;
        changed = true;
        // More than one page of transcript: the next pass carries on from the bookmark.
        if reached < highest {
            break;
        }
    }

    // ── 4: what the record has that this device has not ───────────────
    for _ in 0..MAX_PULL_PAGES {
        let cursors = read_cursors(deps)?;
        let pull = options
            .record
            .ask(
                deps,
                "record:changes",
                json!({ "cursors": cursors, "limit": pull_page_size, "within": null }),
            )
            .await?;
        let data = match pull {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed { unreachable, .. } => {
                result.offline = unreachable;
                if changed {
                    options.changed();
                }
                return Ok(result);
            }
        };
        result.pulled += apply_changes(deps, options, &data).await?;
        // And then what could not be placed before, because this page may be what it waited for.
        result.pulled += retry_pending(deps, options)?;
        // Written after the page is applied: a crash between costs one page read twice.
        ask(
            deps,
            "setSetting",
            vec![json!(CURSOR_KEY), get(&data, "cursors")],
        )?;
        if !truthy(&get(&data, "more")) {
            break;
        }
    }

    // ── 4a: this device's person's messages (EO-726) ──────────────────
    if !pull_messages(deps, options, pull_page_size, &mut result).await? {
        if changed {
            options.changed();
        }
        return Ok(result);
    }

    // ── 4b: the history of a project this device has only just heard of ─
    if !pay_off_backfills(deps, options, &mut result).await? {
        if changed {
            options.changed();
        }
        return Ok(result);
    }

    // ── 5: the files those comments said they had ─────────────────────
    if !fetch_files(deps, options, &mut result).await? {
        if changed {
            options.changed();
        }
        return Ok(result);
    }
    if result.pulled > 0 || result.files > 0 || changed {
        options.changed();
    }
    Ok(result)
}

/// `payOffBackfills(options, result)`: the history of every project this device owes one
/// (EO-325), a few projects and a few pages at a time. False where the record went out of reach.
async fn pay_off_backfills(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    result: &mut DrainResult,
) -> Outcome<bool> {
    let pull_page_size = options.pull_page_size();
    for owed in entries(Some(&ask(
        deps,
        "backfillsOutstanding",
        vec![json!(MAX_BACKFILL_PROJECTS)],
    )?)) {
        let project_id = get(&owed, "projectId");
        let mut cursors = get(&owed, "cursors");
        for _ in 0..MAX_PULL_PAGES {
            let pull = options
                .record
                .ask(
                    deps,
                    "record:changes",
                    json!({ "cursors": cursors, "limit": pull_page_size, "within": project_id }),
                )
                .await?;
            let data = match pull {
                RecordAnswer::Answered(data) => data,
                RecordAnswer::Failed { unreachable, .. } => {
                    result.offline = unreachable;
                    return Ok(false);
                }
            };
            result.pulled += apply_changes(deps, options, &data).await?;
            result.pulled += retry_pending(deps, options)?;
            cursors = get(&data, "cursors");
            ask(
                deps,
                "rememberBackfill",
                vec![project_id.clone(), cursors.clone()],
            )?;
            if !truthy(&get(&data, "more")) {
                // Read to the end of what the record has for this project: the debt is closed.
                ask(
                    deps,
                    "backfillDone",
                    vec![project_id.clone(), json!(deps.now())],
                )?;
                break;
            }
        }
    }
    Ok(true)
}

/// `noteFiles(options, comment, now)`: what a pulled comment says it has files, recorded as
/// wanted.
fn note_files(deps: Deps<'_>, comment: &Value, now: i64) -> Outcome<()> {
    for file in entries(field(comment, "attachments")) {
        want_file(
            deps,
            &get(&file, "id"),
            json!({
                "itemId": get(comment, "itemId"),
                "commentId": get(comment, "commentId"),
                "name": get(&file, "name"),
                "mimeType": get(&file, "mimeType"),
            }),
            now,
        )?;
    }
    Ok(())
}

/// `wantFile(options, attachmentId, about, now)`: remembers, durably, that this device knows
/// about a file and does not hold it.
fn want_file(deps: Deps<'_>, attachment_id: &Value, about: Value, now: i64) -> Outcome<()> {
    if !missing(&ask(deps, "getAttachment", vec![attachment_id.clone()])?) {
        return Ok(());
    }
    if truthy(&ask(
        deps,
        "attachmentWasRemoved",
        vec![attachment_id.clone()],
    )?) {
        return Ok(());
    }
    let mut payload = Map::new();
    payload.insert("id".into(), attachment_id.clone());
    for (key, value) in about.as_object().cloned().unwrap_or_default() {
        if !is_undefined(&value) {
            payload.insert(key, value);
        }
    }
    let waiting = format!("the bytes of {}", text_of(&about, "name"));
    ask(
        deps,
        "remember",
        vec![
            json!("attachment"),
            attachment_id.clone(),
            Value::Object(payload),
            json!(waiting),
            json!(now),
        ],
    )?;
    Ok(())
}

/// `fetchFiles(options, result)`: the files this device knows about and does not hold, a few at
/// a time. False where the record went out of reach.
async fn fetch_files(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    result: &mut DrainResult,
) -> Outcome<bool> {
    let Some(store) = options.attachments else {
        return Ok(true);
    };
    let mut fetched = 0;
    for row in entries(Some(&ask(
        deps,
        "pending",
        vec![json!("attachment"), json!(MAX_FILES_PER_PASS)],
    )?)) {
        if fetched >= MAX_FILES_PER_PASS {
            break;
        }
        let row_id = get(&row, "id");
        let want = get(&row, "payload");
        let want_id = get(&want, "id");
        // Here already, or taken off its item since it was mentioned (EO-702).
        if !missing(&ask(deps, "getAttachment", vec![want_id.clone()])?)
            || truthy(&ask(deps, "attachmentWasRemoved", vec![want_id.clone()])?)
        {
            ask(deps, "settled", vec![json!([row_id])])?;
            continue;
        }
        let answer = options
            .record
            .ask(
                deps,
                "record:attachment",
                json!({ "attachmentId": want_id }),
            )
            .await?;
        let data = match answer {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed { unreachable, .. } => {
                result.offline = unreachable;
                // Left where it is: the want is durable, so a failed fetch costs one pass.
                ask(deps, "triedAgain", vec![json!([row_id])])?;
                return Ok(false);
            }
        };
        fetched += 1;
        if !truthy(&get(&data, "found")) {
            ask(deps, "settled", vec![json!([row_id])])?;
            continue;
        }
        // The comment has to be here before a row can point at it; an item's own file needs its
        // item instead.
        let comment_id = get(&want, "commentId");
        let owner = if comment_id.is_null() {
            deps.get_item(&text_of(&want, "itemId"))?
        } else {
            comments::get_comment(deps.store, &js_text(&comment_id))?
        };
        if owner.is_none() {
            ask(deps, "triedAgain", vec![json!([row_id])])?;
            continue;
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text_of(&data, "dataBase64"))
            .unwrap_or_default();
        let stored = store
            .store_imported(&get(&data, "name"), &get(&data, "mimeType"), bytes)
            .await?;
        let mut row_to_insert = stored.as_object().cloned().unwrap_or_default();
        row_to_insert.insert("id".into(), want_id.clone());
        row_to_insert.insert("itemId".into(), get(&want, "itemId"));
        if !is_undefined(&comment_id) {
            row_to_insert.insert("commentId".into(), comment_id);
        } else {
            row_to_insert.shift_remove("commentId");
        }
        ask(
            deps,
            "insertAttachments",
            vec![json!([Value::Object(row_to_insert)])],
        )?;
        ask(deps, "settled", vec![json!([row_id])])?;
        result.files += 1;
    }
    Ok(true)
}

/// `mirrorRun(options, run)`: a run the record knows about, onto this replica, with the record's
/// own id and stamp.
fn mirror_run(deps: Deps<'_>, run: &Value) -> Outcome<bool> {
    let run_id = text_of(run, "runId");
    let existing = runs::get_run(deps.store, &run_id)?;
    match existing {
        None => {
            runs::create_run(
                deps.store,
                &json!({
                    "id": get(run, "runId"),
                    "itemId": get(run, "itemId"),
                    "agentId": known_agent(deps, &get(run, "agentId"))?,
                    "action": get(run, "action"),
                    "stepId": get(run, "stepId"),
                    "status": get(run, "status"),
                    "attempt": get(run, "attempt"),
                    "initiationId": get(run, "initiationId"),
                    "dryRun": get(run, "dryRun"),
                    "updatedAt": get(run, "updatedAt"),
                }),
            )?;
        }
        // Nothing newer than what is already here.
        Some(existing) if num(&get(&existing, "updatedAt")) >= num(&get(run, "updatedAt")) => {
            return Ok(false);
        }
        Some(_) => {}
    }
    let patch = run_command::run_patch_from(run.clone()).map_err(Thrown)?;
    runs::update_run(deps.store, &run_id, &patch)?;
    settle_mirrored_run(deps, &run_id)?;
    Ok(true)
}

/// `settleMirroredRun(options, runId)`: this device owes the record nothing for this run, unless
/// it wrote part of it too (EO-618).
fn settle_mirrored_run(deps: Deps<'_>, run_id: &str) -> Outcome<()> {
    let run = runs::get_run(deps.store, run_id)?;
    let bookmark = ask(deps, "runSyncBookmark", vec![json!(run_id)])?;
    let Some(run) = run else {
        return Ok(());
    };
    if missing(&bookmark) {
        return Ok(());
    }
    let synced = get(&bookmark, "syncedSeq");
    let own = truthy(&ask(
        deps,
        "hasOwnRunEventsAfter",
        vec![json!(run_id), synced.clone()],
    )?);
    let seq = if own {
        synced
    } else {
        run_events::highest_run_event_seq(deps.store, run_id)?
    };
    ask(
        deps,
        "markRunSynced",
        vec![json!(run_id), seq, get(&run, "status")],
    )?;
    Ok(())
}

/// `sameSurface(a, b)`: the same servers and skills, in any order.
fn same_surface(a: &Value, b: &Value) -> bool {
    let key = |one: &Value| -> String {
        let sorted = |list: &str| -> Value {
            let mut ids: Vec<Value> = entries(field(one, list));
            ids.sort_by(|x, y| js_text(x).encode_utf16().cmp(js_text(y).encode_utf16()));
            Value::Array(ids)
        };
        json!([sorted("mcpServerIds"), sorted("skillIds")]).to_string()
    };
    key(a) == key(b)
}

/// `heldOrSettled(db, agentId, stamp, unarrived, now)`: what has still not arrived kept, or the
/// hold let go when nothing is left.
fn held_or_settled(
    deps: Deps<'_>,
    agent_id: &Value,
    stamp: &Value,
    unarrived: &Value,
    now: i64,
) -> Outcome<bool> {
    if num(&get(unarrived, "missing")) == 0.0 {
        ask(
            deps,
            "settled",
            vec![json!([format!("agentTools:{}", js_text(agent_id))])],
        )?;
        return Ok(true);
    }
    let attached = ask(deps, "getAgentAttachments", vec![agent_id.clone()])?;
    let held = json!({
        "agentId": agent_id,
        "mcpServerIds": get(unarrived, "missingMcpServerIds"),
        "skillIds": get(unarrived, "missingSkillIds"),
        "stamp": stamp,
        "surface": { "mcpServerIds": get(&attached, "mcpServerIds"), "skillIds": get(&attached, "skillIds") },
    });
    ask(
        deps,
        "rememberLatest",
        vec![
            json!("agentTools"),
            agent_id.clone(),
            held,
            json!("the servers and skills it is attached to"),
            json!(now),
        ],
    )?;
    Ok(false)
}

/// `holdArrivingTools(options, agentId, mcpServerIds, skillIds, stamp, now)` (EO-476).
fn hold_arriving_tools(deps: Deps<'_>, agent: &Value, now: i64) -> Outcome<()> {
    let agent_id = get(agent, "id");
    let unarrived = ask(
        deps,
        "attachArrivedTools",
        vec![
            agent_id.clone(),
            get(agent, "mcpServerIds"),
            get(agent, "skillIds"),
        ],
    )?;
    held_or_settled(deps, &agent_id, &get(agent, "revision"), &unarrived, now)?;
    Ok(())
}

/// `attributeWaitingRuns(db, agentId)`: names the agent on every run pulled before it (EO-476).
fn attribute_waiting_runs(deps: Deps<'_>, agent_id: &Value) -> Outcome<()> {
    let waiting = entries(Some(&ask(
        deps,
        "pendingWithKeyPrefix",
        vec![json!("runAgent"), json!(format!("{}:", js_text(agent_id)))],
    )?));
    for row in &waiting {
        ask(
            deps,
            "attributeMirroredRun",
            vec![get(&get(row, "payload"), "runId"), agent_id.clone()],
        )?;
    }
    let ids: Vec<Value> = waiting.iter().map(|row| get(row, "id")).collect();
    ask(deps, "settled", vec![Value::Array(ids)])?;
    Ok(())
}

/// `knownAgent(db, agentId)`: an agent id this replica can resolve, or none.
fn known_agent(deps: Deps<'_>, agent_id: &Value) -> Outcome<Value> {
    if agent_id.is_null() {
        return Ok(Value::Null);
    }
    let found = ask(deps, "getAgent", vec![agent_id.clone()])?;
    Ok(if missing(&found) {
        Value::Null
    } else {
        agent_id.clone()
    })
}

/// `nextBatch(db, batchSize)`: the next page of the queue, cut at the first file.
fn next_batch(deps: Deps<'_>, batch_size: i64) -> Outcome<Vec<Value>> {
    let page = entries(Some(&ask(
        deps,
        "pendingCommands",
        vec![json!(batch_size)],
    )?));
    let first_file = page
        .iter()
        .position(|entry| get(&get(entry, "command"), "kind") == json!("attachment"));
    Ok(match first_file {
        None => page,
        Some(0) => page.into_iter().take(1).collect(),
        Some(at) => page.into_iter().take(at).collect(),
    })
}

/// `carryPrerequisiteRun(db, command, carried, into)`: the run a command points at, in front of
/// the command that points at it (EO-324).
fn carry_prerequisite_run(
    deps: Deps<'_>,
    command: &Value,
    carried: &mut Vec<Value>,
    into: &mut Vec<Value>,
) -> Outcome<()> {
    let Some(run_id) = run_behind(command) else {
        return Ok(());
    };
    if carried.contains(&run_id) {
        return Ok(());
    }
    carried.push(run_id.clone());
    // A run this device no longer has is not sent; the record refuses what names it, in words.
    if let Some(run) = runs::get_run(deps.store, &js_text(&run_id))? {
        into.push(run_command_of(&run)?);
    }
    Ok(())
}

/// `runBehind(command)`: the run a command's foreign key points at.
fn run_behind(command: &Value) -> Option<Value> {
    match get(command, "kind").as_str() {
        Some("comment" | "transition" | "sideCall") => present(command, "runId").cloned(),
        _ => None,
    }
}

/// What `withFileBytes` answers.
struct Loaded {
    commands: Vec<Value>,
    sent: Vec<Value>,
    dropped: Vec<Value>,
}

/// `withFileBytes(options, batch)`: the batch with its files read in, and the commands that no
/// longer have one.
async fn with_file_bytes(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    batch: &[Value],
) -> Outcome<Loaded> {
    let mut loaded = Loaded {
        commands: Vec::new(),
        sent: Vec::new(),
        dropped: Vec::new(),
    };
    let mut carried = Vec::new();
    for entry in batch {
        let command = get(entry, "command");
        if get(&command, "kind") != json!("attachment") {
            carry_prerequisite_run(deps, &command, &mut carried, &mut loaded.commands)?;
            loaded.commands.push(command);
            loaded.sent.push(entry.clone());
            continue;
        }
        let Some(bytes) = read_attachment(deps, options, &get(&command, "attachmentId")).await?
        else {
            loaded.dropped.push(get(entry, "id"));
            continue;
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        loaded
            .commands
            .push(spread(&command, &[("dataBase64", json!(encoded))]));
        loaded.sent.push(entry.clone());
    }
    Ok(loaded)
}

/// `readAttachment(options, attachmentId)`: this machine's copy of a file, or none.
async fn read_attachment(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    attachment_id: &Value,
) -> Outcome<Option<Vec<u8>>> {
    let Some(store) = options.attachments else {
        return Ok(None);
    };
    let record = ask(deps, "getAttachment", vec![attachment_id.clone()])?;
    if missing(&record) {
        return Ok(None);
    }
    store.read(&get(&record, "path")).await
}

/// An item's key as a sentence names it: `item?.key ?? itemId`.
fn key_or(item: Option<&Value>, item_id: &Value) -> String {
    item.and_then(|item| present(item, "key"))
        .map_or_else(|| js_text(item_id), js_text)
}

/// `value || SOMEONE_ELSE`.
fn or_someone_else(value: &Value) -> String {
    if truthy(value) {
        js_text(value)
    } else {
        SOMEONE_ELSE.to_owned()
    }
}

/// `settle(options, entry, said, result)`: what one answered command means for this device.
async fn settle(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    entry: &Value,
    said: &Value,
    result: &mut DrainResult,
) -> Outcome<()> {
    let local = options.local;
    let item_id = get(entry, "itemId");
    let command = get(entry, "command");
    if truthy(&get(said, "applied")) {
        result.sent += 1;
        return Ok(());
    }

    if let Some(superseded) = present(said, "superseded") {
        result.superseded += 1;
        let item = deps.get_item(&js_text(&item_id))?;
        // Said on the item, as an escalation with a human mention (which is the inbox row), and
        // kept on this machine: the other desktops did not make this move.
        let body = record_lines::superseded_line(
            key_or(item.as_ref(), &item_id),
            or_someone_else(&get(superseded, "by")),
            text_of(superseded, "stepId"),
        )
        .map_err(Thrown)?;
        local.post_comment(
            deps.store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "mentions": [{ "type": "human" }],
                "body": body,
                "staysHere": true,
            }),
        )?;
        // The record's truth is not written here: the pull at the end of this pass carries it.
        return Ok(());
    }

    if let Some(refusal) = present(said, "notPermitted") {
        // Something this person may not do on a group-owned human step (EO-368): told, with the
        // group or the holder named, and what this machine showed at once put back.
        result.refused += 1;
        let item = deps.get_item(&js_text(&item_id))?;
        let key = key_or(item.as_ref(), &item_id);
        let act = act_of(deps, &command)?;
        let reader = ask(deps, "signedInPersonId", Vec::new())?;
        let body = record_lines::step_refusal_line(key, act.into(), refusal.clone(), reader)
            .map_err(Thrown)?;
        local.post_comment(
            deps.store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "mentions": [{ "type": "human" }],
                "body": body,
                "staysHere": true,
            }),
        )?;
        // The step first, mirrored, through the one writer of `stepId` (invariant 1).
        let to_step = get(refusal, "stepId");
        if get(&command, "kind") == json!("transition")
            && let Some(item) = &item
            && !to_step.is_null()
            && get(item, "stepId") != to_step
        {
            let mut transition = Map::new();
            transition.insert("itemId".into(), item_id.clone());
            transition.insert("toStepId".into(), to_step);
            let to_pipeline = get(refusal, "pipelineId");
            if !to_pipeline.is_null() && to_pipeline != get(item, "pipelineId") {
                transition.insert("toPipelineId".into(), to_pipeline);
            }
            transition.insert("actor".into(), json!("engine"));
            transition.insert(
                "reason".into(),
                json!("your organisation's record did not apply this move"),
            );
            transition.insert("mirrored".into(), Value::Bool(true));
            local.apply_transition(deps.store, &Value::Object(transition))?;
        }
        // Then who holds it, after the step.
        let holder = get(said, "holder");
        if !holder.is_null() {
            ask(
                deps,
                "setReplicaAssignee",
                vec![item_id.clone(), get(&holder, "person")],
            )?;
        }
        // An item file put on or taken off by somebody the record says may not (EO-702).
        if get(&command, "kind") == json!("attachment") && get(&command, "commentId").is_null() {
            let taken = ask(
                deps,
                "removeItemAttachment",
                vec![
                    get(&command, "attachmentId"),
                    json!({ "announce": false, "tellJira": false }),
                ],
            )?;
            if !missing(&taken)
                && let Some(store) = options.attachments
                && let Some(removing) = store.remove_managed(&taken)
            {
                removing.await?;
            }
        }
        if get(&command, "kind") == json!("attachmentRemoval") {
            let attachment_id = get(&command, "attachmentId");
            ask(deps, "forgetAttachmentRemoval", vec![attachment_id.clone()])?;
            let name = get(&command, "name");
            want_file(
                deps,
                &attachment_id,
                json!({
                    "itemId": get(&command, "itemId"),
                    "commentId": null,
                    "name": if truthy(&name) { name } else { json!("the file") },
                    "mimeType": get(&command, "mimeType"),
                }),
                deps.now(),
            )?;
        }
        return Ok(());
    }

    if let Some(held_by) = present(said, "heldBy") {
        // A claim that lost (EO-367): told, naming who has it, and the holder put back on this copy.
        result.superseded += 1;
        let item = deps.get_item(&js_text(&item_id))?;
        let name = or_someone_else(&get(held_by, "name"));
        let body = record_lines::claim_dropped_line(key_or(item.as_ref(), &item_id), name.clone())
            .map_err(Thrown)?;
        local.post_comment(
            deps.store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "mentions": [{ "type": "human" }],
                "body": body,
                "staysHere": true,
            }),
        )?;
        ask(
            deps,
            "setReplicaAssignee",
            vec![
                item_id,
                json!({ "id": get(held_by, "personId"), "name": name }),
            ],
        )?;
        return Ok(());
    }

    result.refused += 1;
    // A claim or an assignment the record refused outright (EO-367): who the record says holds
    // the item, put back beside the sentence.
    let holder = get(said, "holder");
    if matches!(
        get(&command, "kind").as_str(),
        Some("claim" | "assign" | "takeover")
    ) && !holder.is_null()
    {
        ask(
            deps,
            "setReplicaAssignee",
            vec![item_id.clone(), get(&holder, "person")],
        )?;
    }
    let problem = present(said, "problem").map_or_else(|| "no reason given".to_owned(), js_text);
    local.post_comment(
        deps.store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "body": format!("Your organisation's record would not accept a change EO had waiting for it: {problem} EO has dropped it rather than retrying something the record has refused."),
            // An account of this machine's queue, for the person at it.
            "staysHere": true,
        }),
    )?;
    Ok(())
}

/// `actOf(command)`: what a queued command was, in the words a refusal names it with (EO-368).
fn act_of(deps: Deps<'_>, command: &Value) -> Outcome<&'static str> {
    Ok(match get(command, "kind").as_str() {
        Some("claim") => "claim",
        Some("takeover") => "takeover",
        Some("transition") => {
            let reason = field(command, "reason").cloned().unwrap_or(Value::Null);
            if truthy(&ask(deps, "isDecision", vec![reason])?) {
                "decision"
            } else {
                "move"
            }
        }
        _ => "edit",
    })
}

/// `changes[list]`, empty where the record sent none.
fn list(changes: &Value, name: &str) -> Vec<Value> {
    entries(field(changes, name))
}

/// `applyChanges(options, changes)`: the record's changes, into the replica — projects and
/// graphs, then what stands on them, parents before children.
async fn apply_changes(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    changes: &Value,
) -> Outcome<i64> {
    let now = deps.now();
    let mut applied = 0;

    for project in list(changes, "projects") {
        // Whether this desktop is meeting it for the first time, asked before the write (EO-325).
        let new_here = missing(&ask(deps, "getProject", vec![get(&project, "id")])?);
        let outcome = ask(
            deps,
            "upsertReplicaProject",
            vec![json!({
                "id": get(&project, "id"),
                "name": get(&project, "name"),
                "keyPrefix": get(&project, "keyPrefix"),
                "managedAt": get(&project, "managedAt"),
                "keptLocalAt": null,
                "adoptingAt": null,
                "archivedAt": null,
                "ownerId": get(&project, "ownerId"),
                "createdAt": get(&project, "createdAt"),
                "updatedAt": get(&project, "updatedAt"),
            })],
        )?;
        let skipped = outcome == json!("skipped");
        applied += if skipped { 0 } else { 1 };
        // If it is new here, its history is owed (`record_backfills`).
        if new_here && !skipped {
            ask(
                deps,
                "wantBackfill",
                vec![get(&project, "id"), start(), json!(deps.now())],
            )?;
        }
    }
    // The types before anything filed under one (EO-325).
    for kind in list(changes, "itemTypes") {
        ask(deps, "upsertReplicaItemType", vec![kind])?;
        applied += 1;
    }
    // What the organisation has published, before the graphs (EO-329).
    for published in list(changes, "publishedSections") {
        ask(deps, "publishSection", vec![published.clone()])?;
        let document = get(&published, "document");
        let written = ask(deps, "applySectionDocument", vec![document.clone()])?;
        applied += 1 + num(&written) as i64;
        let agents = if document.is_null() || missing(&document) {
            Vec::new()
        } else {
            entries(present(&document, "agents"))
        };
        for agent in agents {
            let agent_id = get(&agent, "id");
            attribute_waiting_runs(deps, &agent_id)?;
            if get(&agent, "deletedAt").is_null()
                && ask(deps, "recordStampOf", vec![agent_id.clone()])? == get(&agent, "revision")
            {
                hold_arriving_tools(deps, &agent, now)?;
            }
        }
    }
    let pipelines = list(changes, "pipelines");
    for pipeline in &pipelines {
        ask(deps, "upsertReplicaPipeline", vec![pipeline.clone()])?;
        applied += 1;
    }
    // A pipeline the record holds now has its template updates held there (EO-534).
    if !pipelines.is_empty() || !list(changes, "publishedSections").is_empty() {
        for pipeline in entries(Some(&ask(deps, "listPipelines", Vec::new())?)) {
            let pipeline_id = get(&pipeline, "id");
            if truthy(&ask(deps, "heldByTheRecord", vec![pipeline_id.clone()])?) {
                ask(deps, "retireObsoleteHold", vec![pipeline_id, json!(now)])?;
            }
        }
    }
    // The record-held projects' own skills (EO-513), newer wins.
    for skill in list(changes, "skills") {
        let here = ask(deps, "getSkill", vec![get(&skill, "id")])?;
        if !missing(&here) && num(&get(&here, "updatedAt")) > num(&get(&skill, "updatedAt")) {
            continue;
        }
        let project_id = get(&skill, "projectId");
        let mut row = skill.as_object().cloned().unwrap_or_default();
        row.shift_remove("projectId");
        let row = Value::Object(row);
        let taken = ask(
            deps,
            "upsertReplicaSkill",
            vec![row.clone(), project_id.clone()],
        )?;
        if !truthy(&get(&taken, "ok")) {
            ask(
                deps,
                "holdSkillCopy",
                vec![row, project_id, get(&taken, "problem")],
            )?;
            continue;
        }
        applied += 1;
    }
    // What a lock kept out before, written now; what it still keeps out, told once (EO-714).
    applied += entries(Some(&ask(deps, "releaseHeldSkillCopies", Vec::new())?)).len() as i64;
    ask(deps, "tellHeldSkillCopies", vec![json!(now)])?;
    // The record-held projects' own agents (EO-476).
    for agent in list(changes, "agents") {
        if place(deps, options, "agent", &text_of(&agent, "id"), &agent, now)? {
            applied += 1;
        }
    }

    // The agents the graphs name that this machine does not have (EO-877).
    let mut told_of_agents = truthy(&ask(deps, "settleMissingStepAgents", vec![json!(now)])?);
    for pipeline in &pipelines {
        if truthy(&ask(
            deps,
            "noticeMissingStepAgents",
            vec![pipeline.clone(), json!(now)],
        )?) {
            told_of_agents = true;
        }
    }
    if told_of_agents {
        deps.push("messages:changed", json!({}));
    }

    // Items first, then everything that hangs off one.
    for item in list(changes, "items") {
        if place(deps, options, "item", &text_of(&item, "id"), &item, now)? {
            applied += 1;
        }
    }
    for run in list(changes, "runs") {
        if place(deps, options, "run", &text_of(&run, "runId"), &run, now)? {
            applied += 1;
        }
    }
    for transition in list(changes, "transitions") {
        if place(
            deps,
            options,
            "transition",
            &text_of(&transition, "id"),
            &transition,
            now,
        )? {
            applied += 1;
        }
    }
    for comment in list(changes, "comments") {
        if place(
            deps,
            options,
            "comment",
            &text_of(&comment, "commentId"),
            &comment,
            now,
        )? {
            applied += 1;
        }
    }
    // Not through `place`: an attachment's pending row is the want itself.
    for file in list(changes, "attachments") {
        want_file(
            deps,
            &get(&file, "id"),
            json!({
                "itemId": get(&file, "itemId"),
                "commentId": get(&file, "commentId"),
                "name": get(&file, "name"),
                "mimeType": get(&file, "mimeType"),
            }),
            now,
        )?;
    }
    // Item files somebody took off elsewhere (EO-702).
    for removal in list(changes, "attachmentRemovals") {
        let removed = ask(
            deps,
            "removeItemAttachment",
            vec![
                get(&removal, "attachmentId"),
                json!({ "announce": false, "tellJira": false, "now": get(&removal, "ts") }),
            ],
        )?;
        if missing(&removed) {
            ask(
                deps,
                "noteAttachmentRemoved",
                vec![
                    get(&removal, "attachmentId"),
                    get(&removal, "itemId"),
                    get(&removal, "ts"),
                ],
            )?;
            continue;
        }
        if let Some(store) = options.attachments
            && let Some(removing) = store.remove_managed(&removed)
        {
            removing.await?;
        }
        applied += 1;
    }
    for group in list(changes, "runEvents") {
        let Some(first) = entries(field(&group, "events")).into_iter().next() else {
            continue;
        };
        let key = format!("{}:{}", text_of(&group, "runId"), text_of(&first, "seq"));
        if place(deps, options, "runEvents", &key, &group, now)? {
            applied += 1;
        }
    }
    for pin in list(changes, "pins") {
        if place(deps, options, "pin", &text_of(&pin, "commentId"), &pin, now)? {
            applied += 1;
        }
    }
    // Mentions somebody answered or dismissed elsewhere (EO-325), keyed by comment and target.
    for one in list(changes, "mentions") {
        let target = present(&one, "targetId").map(js_text).unwrap_or_default();
        let key = format!(
            "{}:{}:{target}",
            text_of(&one, "commentId"),
            text_of(&one, "targetType")
        );
        if place(deps, options, "mention", &key, &one, now)? {
            applied += 1;
        }
    }
    // Where each watch stands (EO-456), keyed by item and step.
    for watch in list(changes, "watches") {
        let key = format!(
            "{}:{}",
            text_of(&watch, "itemId"),
            text_of(&watch, "stepId")
        );
        if place(deps, options, "watch", &key, &watch, now)? {
            applied += 1;
        }
    }
    // The memory of the projects the record holds (EO-482).
    for entry in list(changes, "memories") {
        if place(deps, options, "memory", &text_of(&entry, "id"), &entry, now)? {
            applied += 1;
        }
    }
    Ok(applied)
}

/// `pullMessages(options, pullPageSize, result)`: the messages the record holds for this device's
/// person, changed since the cursor (EO-726). False only where the record could not be reached.
async fn pull_messages(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    pull_page_size: i64,
    result: &mut DrainResult,
) -> Outcome<bool> {
    let now = deps.now();
    // Whose messages the record answers with, and every page asked on the one sign-in (EO-918).
    let recipient_id = ask(deps, "signedInPersonId", Vec::new())?;
    let Some(session) = options.record.session() else {
        return Ok(true);
    };
    let mut pulled = 0;
    let mut still_open: Option<Value> = None;
    for _ in 0..MAX_PULL_PAGES {
        let cursor = read_messages_cursor(deps, options.device_id)?;
        let pull = session
            .ask(
                deps,
                "record:messages",
                json!({ "deviceId": options.device_id, "cursor": cursor, "limit": pull_page_size }),
            )
            .await?;
        let data = match pull {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed { unreachable, .. } => {
                result.offline = unreachable;
                if unreachable {
                    return Ok(false);
                }
                break;
            }
        };
        // Read from the beginning: what this replica holds handled of theirs is replaced by what
        // the record still keeps, and what an older pass deferred of theirs dropped (EO-918).
        if get(&cursor, "ts") == json!(0) && get(&cursor, "id") == json!("") {
            pulled += num(&ask(
                deps,
                "forgetHandledRecordMessages",
                vec![recipient_id.clone()],
            )?) as i64;
            ask(deps, "forgetPendingMessagesOf", vec![recipient_id.clone()])?;
        }
        for message in entries(field(&data, "messages")) {
            if place(
                deps,
                options,
                "message",
                &text_of(&message, "id"),
                &message,
                now,
            )? {
                pulled += 1;
            }
        }
        let mut kept = get(&data, "cursor")
            .as_object()
            .cloned()
            .unwrap_or_default();
        kept.insert("deviceId".into(), json!(options.device_id));
        kept.insert("handledBy".into(), json!(MESSAGES_CURSOR_KEEPS_HANDLER));
        ask(
            deps,
            "setSetting",
            vec![json!(MESSAGES_CURSOR_KEY), Value::Object(kept)],
        )?;
        still_open = Some(get(&data, "open"));
        if !truthy(&get(&data, "more")) {
            break;
        }
    }
    // An open copy the record no longer holds open was handled elsewhere and swept there.
    if let Some(open) = still_open.filter(|open| !open.is_null()) {
        let mut ids: Vec<Value> = Vec::new();
        for id in entries(Some(&open)) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        pulled += num(&ask(
            deps,
            "forgetMessagesGoneFromTheRecord",
            vec![recipient_id, json!({ "$set": ids })],
        )?) as i64;
    }
    result.pulled += pulled;
    // The inbox, the badge and the OS notification listen for this.
    if pulled > 0 {
        deps.push("messages:changed", json!({}));
    }
    Ok(true)
}

/// The kinds `retryPending` retries, parents before children (`attachment` is a want, not a held
/// write, and `fetchFiles` ends it).
const RETRIED: [&str; 12] = [
    "agent",
    "agentTools",
    "item",
    "run",
    "transition",
    "comment",
    "runEvents",
    "pin",
    "mention",
    "watch",
    "memory",
    "message",
];

/// `retryPending(options)`: everything the record has said that could not be written down yet,
/// tried again.
fn retry_pending(deps: Deps<'_>, options: &DrainOptions<'_>) -> Outcome<i64> {
    let now = deps.now();
    let mut applied = 0;
    for kind in RETRIED {
        let waiting = entries(Some(&ask(
            deps,
            "pending",
            vec![json!(kind), json!(MAX_RETRIES_PER_PASS)],
        )?));
        let mut done = Vec::new();
        let mut again = Vec::new();
        for row in waiting {
            if apply(deps, options, kind, &get(&row, "payload"), now)?.0 {
                done.push(get(&row, "id"));
                applied += 1;
            } else {
                again.push(get(&row, "id"));
            }
        }
        ask(deps, "settled", vec![Value::Array(done)])?;
        ask(deps, "triedAgain", vec![Value::Array(again)])?;
    }
    Ok(applied)
}

/// `place(options, kind, key, payload, now)`: one row from the record, written down, or kept for
/// later in `record_pending`. The cursors still advance.
fn place(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    kind: &str,
    key: &str,
    payload: &Value,
    now: i64,
) -> Outcome<bool> {
    let (placed, waiting_for) = apply(deps, options, kind, payload, now)?;
    if placed {
        return Ok(true);
    }
    let Some(waiting_for) = waiting_for else {
        return Ok(false);
    };
    // An agent, a memory and a message change on the record while they wait: the newest copy.
    let remember = if matches!(kind, "agent" | "memory" | "message") {
        "rememberLatest"
    } else {
        "remember"
    };
    ask(
        deps,
        remember,
        vec![
            json!(kind),
            json!(key),
            payload.clone(),
            waiting_for,
            json!(now),
        ],
    )?;
    Ok(false)
}

/// `settleMirroredMentions(db, comment)`: a mirrored comment's mentions, as the record has them
/// (EO-325): only the ones that are not open.
fn settle_mirrored_mentions(deps: Deps<'_>, comment: &Value) -> Outcome<()> {
    for mention in entries(field(comment, "mentions")) {
        if get(&mention, "status") == json!("open") {
            continue;
        }
        let answered_by = answered_by(deps, &get(&mention, "addressedBy"))?;
        let target_type = get(&mention, "type");
        let target_id = if target_type == json!("agent") {
            get(&mention, "agentId")
        } else {
            get(&mention, "personId")
        };
        comments::settle_mention(
            deps.store,
            &settlement(
                get(comment, "commentId"),
                target_type,
                target_id,
                get(&mention, "status"),
                answered_by,
            ),
        )?;
    }
    Ok(())
}

/// `{ commentId, targetType, targetId, status, addressedBy }`, `undefined` left out.
fn settlement(
    comment_id: Value,
    target_type: Value,
    target_id: Value,
    status: Value,
    addressed_by: Value,
) -> Value {
    let mut out = Map::new();
    for (key, value) in [
        ("commentId", comment_id),
        ("targetType", target_type),
        ("targetId", target_id),
        ("status", status),
        ("addressedBy", addressed_by),
    ] {
        if !is_undefined(&value) {
            out.insert(key.into(), value);
        }
    }
    Value::Object(out)
}

/// `addressedBy !== null && getComment(db, addressedBy) !== undefined ? addressedBy : null`: the
/// reply kept only where it is here, since `addressed_by` is a foreign key.
fn answered_by(deps: Deps<'_>, addressed_by: &Value) -> Outcome<Value> {
    if addressed_by.is_null() {
        return Ok(Value::Null);
    }
    Ok(
        if comments::get_comment(deps.store, &js_text(addressed_by))?.is_some() {
            addressed_by.clone()
        } else {
            Value::Null
        },
    )
}

/// `mirrorRecordComment(db, local, comment)`: one comment the record holds, written into this
/// replica as the record has it (EO-325): its mentions as the record resolved them, never
/// re-parsed, and each one's status as the record last knew it. The pull's door, and the one a
/// replica uses when it is handed a comment with an answer (EO-533).
pub fn mirror_record_comment(
    deps: Deps<'_>,
    local: &LocalRecord,
    comment: &Value,
) -> Outcome<Value> {
    let mentions: Vec<Value> = entries(field(comment, "mentions"))
        .iter()
        .map(|mention| {
            if get(mention, "type") == json!("agent") {
                json!({ "type": "agent", "agentId": get(mention, "agentId") })
            } else {
                match present(mention, "personId") {
                    None => json!({ "type": "human" }),
                    Some(person) => json!({ "type": "human", "personId": person }),
                }
            }
        })
        .collect();
    let mut input = Map::new();
    for (key, value) in [
        ("id", get(comment, "commentId")),
        ("itemId", get(comment, "itemId")),
        (
            "author",
            author_of(&get(comment, "authorType"), &get(comment, "authorId")),
        ),
        ("body", get(comment, "body")),
        ("kind", get(comment, "kindOfComment")),
        ("options", get(comment, "options")),
        ("runId", get(comment, "runId")),
        ("parentId", get(comment, "parentId")),
        ("createdAt", get(comment, "createdAt")),
        // The record's resolution, kept rather than redone.
        ("mentions", Value::Array(mentions)),
        ("parseBodyMentions", Value::Bool(false)),
        ("resolveMentions", Value::Bool(false)),
        ("pinned", get(comment, "pinned")),
        // Written on another machine: neither this one's to push to a tracker nor to send back.
        ("staysHere", Value::Bool(true)),
    ] {
        if !is_undefined(&value) {
            input.insert(key.into(), value);
        }
    }
    let mirrored = local.post_comment(deps.store, &Value::Object(input))?;
    // …and whether each of those is still waiting (EO-325, review).
    settle_mirrored_mentions(deps, comment)?;
    Ok(mirrored)
}

/// `apply(options, kind, payload, now)`: what became of one row — placed, or what it waits for
/// (none where it can never be resolved here).
fn apply(
    deps: Deps<'_>,
    options: &DrainOptions<'_>,
    kind: &str,
    payload: &Value,
    now: i64,
) -> Outcome<(bool, Option<Value>)> {
    let local = options.local;
    const PLACED: (bool, Option<Value>) = (true, None);
    let waiting = |what: String| Ok((false, Some(Value::String(what))));
    match kind {
        "agent" => {
            // A record-held project's own agent (EO-476).
            let outcome = ask(deps, "upsertReplicaProjectAgent", vec![payload.clone()])?;
            if outcome == json!("waiting") {
                return waiting(format!("project {}", text_of(payload, "projectId")));
            }
            if outcome == json!("kept") {
                return waiting("the agents section to be published".into());
            }
            if outcome == json!("written") {
                let agent_id = get(payload, "id");
                ask(
                    deps,
                    "settled",
                    vec![json!([format!("agent:{}", js_text(&agent_id))])],
                )?;
                attribute_waiting_runs(deps, &agent_id)?;
                if get(payload, "deletedAt").is_null() {
                    hold_arriving_tools(deps, payload, now)?;
                }
            }
            Ok(PLACED)
        }
        "agentTools" => {
            // Only while the copy they belong to is still the one here, and nobody here has
            // changed its surface since.
            let agent_id = get(payload, "agentId");
            let stamp = get(payload, "stamp");
            if ask(deps, "recordStampOf", vec![agent_id.clone()])? != stamp {
                return Ok(PLACED);
            }
            let attached = ask(deps, "getAgentAttachments", vec![agent_id.clone()])?;
            if !same_surface(&attached, &get(payload, "surface")) {
                return Ok(PLACED);
            }
            let unarrived = ask(
                deps,
                "attachArrivedTools",
                vec![
                    agent_id.clone(),
                    get(payload, "mcpServerIds"),
                    get(payload, "skillIds"),
                ],
            )?;
            if held_or_settled(deps, &agent_id, &stamp, &unarrived, now)? {
                return Ok(PLACED);
            }
            waiting("the servers and skills it is attached to".into())
        }
        "item" => {
            if ask(deps, "upsertReplicaItem", vec![payload.clone()])? != json!("skipped") {
                return Ok(PLACED);
            }
            // An item whose type has not arrived yet is held on the type's id (EO-325); one whose
            // step this installation does not have waits for nothing it can do anything about.
            let type_id = get(payload, "typeId");
            if missing(&ask(deps, "getItemType", vec![type_id.clone()])?) {
                return Ok((false, Some(type_id)));
            }
            Ok((false, None))
        }
        "run" => {
            if deps.get_item(&text_of(payload, "itemId"))?.is_none() {
                return waiting(format!("item {}", text_of(payload, "itemId")));
            }
            mirror_run(deps, payload)?;
            // Written as nobody's when its agent is not here yet (EO-476), and named when it lands.
            let agent_id = get(payload, "agentId");
            if !agent_id.is_null() && missing(&ask(deps, "getAgent", vec![agent_id.clone()])?) {
                let agent = js_text(&agent_id);
                ask(
                    deps,
                    "remember",
                    vec![
                        json!("runAgent"),
                        json!(format!("{agent}:{}", text_of(payload, "runId"))),
                        json!({ "runId": get(payload, "runId"), "agentId": agent_id }),
                        json!(format!("agent {agent}")),
                        json!(now),
                    ],
                )?;
            }
            Ok(PLACED)
        }
        "memory" => {
            // Newer wins (EO-482).
            let waiting_for = ask(deps, "memoryWaitingFor", vec![payload.clone()])?;
            if !waiting_for.is_null() {
                return Ok((false, Some(waiting_for)));
            }
            ask(deps, "writeArrivedMemory", vec![payload.clone()])?;
            Ok(PLACED)
        }
        "message" => {
            // Held until its project is here, with the newest copy (EO-726).
            if ask(deps, "upsertReplicaMessage", vec![payload.clone()])? == json!("waiting") {
                let project = present(payload, "projectId")
                    .map(js_text)
                    .unwrap_or_default();
                return waiting(format!("project {project}"));
            }
            Ok(PLACED)
        }
        "watch" => {
            // Where a watch stands on the record (EO-456), unless this device still owes the
            // record a report about it.
            if deps.get_item(&text_of(payload, "itemId"))?.is_none() {
                return waiting(format!("item {}", text_of(payload, "itemId")));
            }
            if truthy(&ask(
                deps,
                "hasQueuedWatch",
                vec![get(payload, "itemId"), get(payload, "stepId")],
            )?) {
                return Ok(PLACED);
            }
            ask(deps, "mirrorItemWatch", vec![payload.clone()])?;
            Ok(PLACED)
        }
        "transition" => {
            // Already here, which every pull says about its own boundary.
            if truthy(&ask(deps, "hasTransition", vec![get(payload, "id")])?) {
                return Ok(PLACED);
            }
            if deps.get_item(&text_of(payload, "itemId"))?.is_none() {
                return waiting(format!("item {}", text_of(payload, "itemId")));
            }
            // The record's own move, copied home, mirrored so it is not queued back.
            let mut transition = Map::new();
            for (key, value) in [
                ("id", get(payload, "id")),
                ("itemId", get(payload, "itemId")),
                ("toStepId", get(payload, "toStepId")),
                ("actor", get(payload, "actor")),
                ("reason", get(payload, "reason")),
                ("mirrored", Value::Bool(true)),
            ] {
                if !is_undefined(&value) {
                    transition.insert(key.into(), value);
                }
            }
            local.apply_transition(deps.store, &Value::Object(transition))?;
            Ok(PLACED)
        }
        "comment" => {
            if deps.get_item(&text_of(payload, "itemId"))?.is_none() {
                return waiting(format!("item {}", text_of(payload, "itemId")));
            }
            // A comment written during a run names it; the run may be a page behind.
            let run_id = get(payload, "runId");
            if !run_id.is_null() && runs::get_run(deps.store, &js_text(&run_id))?.is_none() {
                return waiting(format!("run {}", js_text(&run_id)));
            }
            // The files are noted whether or not the comment is new.
            note_files(deps, payload, now)?;
            // Already said, and a comment is immutable once it is.
            if comments::get_comment(deps.store, &text_of(payload, "commentId"))?.is_some() {
                return Ok(PLACED);
            }
            mirror_record_comment(deps, local, payload)?;
            Ok(PLACED)
        }
        "runEvents" => {
            let run_id = text_of(payload, "runId");
            if runs::get_run(deps.store, &run_id)?.is_none() {
                return waiting(format!("run {run_id}"));
            }
            let events: Vec<Value> = entries(field(payload, "events"))
                .iter()
                .map(|event| {
                    json!({
                        "seq": get(event, "seq"),
                        "ts": get(event, "ts"),
                        "type": get(event, "type"),
                        "payload": get(event, "payload"),
                    })
                })
                .collect();
            // The author the record recorded: which machine the work happened on.
            let added = ask(
                deps,
                "appendSyncedRunEvents",
                vec![
                    get(payload, "runId"),
                    present(payload, "deviceId")
                        .cloned()
                        .unwrap_or_else(|| json!("")),
                    Value::Array(events),
                ],
            )?;
            // And the bookmark moves with them.
            if num(&added) > 0.0 {
                settle_mirrored_run(deps, &run_id)?;
                if let Some(heard) = options.on_run_events {
                    heard(&run_id);
                }
            }
            Ok(PLACED)
        }
        "mention" => {
            // Waits for the comment rather than being dropped.
            let comment_id = text_of(payload, "commentId");
            if comments::get_comment(deps.store, &comment_id)?.is_none() {
                return waiting(format!("comment {comment_id}"));
            }
            let answered = answered_by(deps, &get(payload, "addressedBy"))?;
            comments::settle_mention(
                deps.store,
                &settlement(
                    get(payload, "commentId"),
                    get(payload, "targetType"),
                    get(payload, "targetId"),
                    get(payload, "status"),
                    answered,
                ),
            )?;
            Ok(PLACED)
        }
        "pin" => {
            let comment_id = text_of(payload, "commentId");
            let Some(comment) = comments::get_comment(deps.store, &comment_id)? else {
                return waiting(format!("comment {comment_id}"));
            };
            if get(&comment, "pinned") == get(payload, "pinned") {
                return Ok(PLACED);
            }
            // `staysHere`, and the record's own clock.
            comments::set_comment_pinned(
                deps.store,
                &comment_id,
                truthy(&get(payload, "pinned")),
                &json!({ "staysHere": true, "at": get(payload, "ts") }),
            )?;
            Ok(PLACED)
        }
        other => Err(Thrown(format!("no held kind {other}"))),
    }
}

/// `authorOf(type, id)`: an author this version has no word for is `engine`.
fn author_of(kind: &Value, id: &Value) -> Value {
    match kind.as_str() {
        Some("agent") if !id.is_null() && !is_undefined(id) => {
            json!({ "type": "agent", "agentId": id })
        }
        Some(kind @ ("human" | "engine" | "module")) => json!({ "type": kind }),
        _ => json!({ "type": "engine" }),
    }
}
