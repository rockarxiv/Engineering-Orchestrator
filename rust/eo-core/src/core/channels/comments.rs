//! `comments:post` (rust/W8.md C3): a person's comment, as `postCommentCommand` and
//! `postHumanComment` (`ipc/domainCommands.ts`) post it, answered on the core's actor under
//! `core` so a reply resumes a parked run and a message is said into a running turn with no
//! backend between (invariant 4: the comment is the record, posted before anything is delivered).
//!
//! In the TypeScript's order: the refusals (no words and no file, a mention nobody answers to,
//! a system agent that is gone or answering a stop on testing a draft in the person's place);
//! the files a comment names by path (EO-700), only where an MCP host stamped the grant
//! (`pathsFrom`), every one checked before anything is written and stored all or nothing; the
//! staged files moved into the store (`AttachmentStorage.prepare`); the comment, under the
//! person's name (`humanAuthor(actingCaller(…))`) or, on a trial item, the system agent's with
//! the note saying it stood in (EO-585), through the store's `postComment` (invariants 3 and 6
//! are the store's); the delivery into the turn that is running (`deliverToLiveRun`, EO-176),
//! answered within `STEER_REPLY_WITHIN_MS` and finished on its own after (EO-558); the person's
//! answer to a stop on testing a draft (`answerTrialStop`, EO-586); and the parked run resumed,
//! unless the agent is still owed an answer (KAN-29), or the scheduler told.
//!
//! What it asks of the running supervisor is [`LiveSupervisor`]'s: `resumeItem` and `steerRun`
//! (S7's, in the core), `notifyStateChange`, a timer, and the attachment store. A refusal of a
//! call naming files is an answer (`problem`), as there; every other throw is the packaged
//! build's "Internal error". Parity: `apps/desktop/src/main/shell/ported.commentsPost.test.ts`
//! records `ported-comments-post.json`, replayed by `apps/shell/tests/ported/comments_post.rs`.

use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::task::Poll;

use serde_json::{Map, Value, json};

use super::checks::{
    Acting, Checked, acting, acting_agent, attachment_ids, done, flag, nullable_string, string,
    strings_of, text_or,
};
use super::commands::{field, text};
use super::live::LiveSupervisor;
use super::removals::{self, Removal};
use crate::core::repo::StoreUnported;
use crate::core::roles::posters::unanswered_questions;
use crate::core::store::sql::{first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items, runs};
use crate::core::supervisor::asked::JsSet;
use crate::core::supervisor::escalation::resolve_and_validate_mentions;
use crate::core::supervisor::folder_kind::media_type_for;
use crate::core::supervisor::run_attachments::{
    MAX_COMMENT_ATTACHMENTS, RunFileStore, check_run_file, read_run_file,
};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::trials::on_behalf::{acting_agent_for, with_on_your_behalf_note};
use crate::core::trials::trial_loop::{
    agent_stop_answer_refusal, answer_trial_stop, trial_discarded,
};
use crate::core::unported::{Deps, Unported};
use crate::ported::{expected, js_trim, object};

/// `STEER_REPLY_WITHIN_MS` (EO-558): how long a post waits on the backend to take a message into
/// the running turn before answering the person anyway.
pub const STEER_REPLY_WITHIN_MS: u64 = 1_000;

/// `LOCAL_PERSON_ID`.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// Where an MCP host lets a call name files from (`PathsFromSchema`).
#[derive(Debug, Clone, PartialEq)]
pub enum PathsFrom {
    /// A client of the external host: any absolute path the person's account can read.
    Anywhere,
    /// The system agent: only inside the directory its turn runs in, if it runs in one.
    Directory(Option<String>),
}

/// `comments:post`'s payload, as zod hands it to the handler.
pub struct Post {
    pub item_id: String,
    pub body: String,
    pub attachment_ids: Option<Vec<String>>,
    pub mentions: Vec<String>,
    pub pinned: bool,
    pub parent_id: Option<String>,
    pub delivery: Option<String>,
    pub paths: Option<Vec<String>>,
    pub paths_from: Option<PathsFrom>,
    pub acting: Acting,
    pub acting_agent_id: Option<String>,
}

// ── The payload ─────────────────────────────────────────────────────

/// `CommentPathsSchema`: `z.array(z.string().min(1)).max(8)`, optional; more than eight is the
/// one issue said.
fn paths(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Option<Vec<String>>> {
    match fields.get("paths") {
        None => Some(None),
        Some(Value::Array(items)) if items.len() > MAX_COMMENT_ATTACHMENTS => {
            issues.push(format!(
                "Too big: expected array to have <={MAX_COMMENT_ATTACHMENTS} items"
            ));
            None
        }
        Some(Value::Array(items)) => {
            let before = issues.len();
            let mut kept = Vec::new();
            for item in items {
                match item {
                    Value::String(path) if path.is_empty() => {
                        issues.push("Too small: expected string to have >=1 characters".into());
                    }
                    Value::String(path) => kept.push(path.clone()),
                    other => issues.push(expected("string", Some(other))),
                }
            }
            (issues.len() == before).then_some(Some(kept))
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// `PathsFromSchema`, optional: a union told apart by `kind`.
fn paths_from(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Option<PathsFrom>> {
    let grant = match fields.get("pathsFrom") {
        None => return Some(None),
        Some(Value::Object(grant)) => grant,
        other => {
            issues.push(expected("object", other));
            return None;
        }
    };
    match grant.get("kind").and_then(Value::as_str) {
        Some("anywhere") => Some(Some(PathsFrom::Anywhere)),
        Some("directory") => match grant.get("directory") {
            Some(Value::Null) => Some(Some(PathsFrom::Directory(None))),
            Some(Value::String(directory)) => {
                Some(Some(PathsFrom::Directory(Some(directory.clone()))))
            }
            other => {
                issues.push(expected("string", other));
                None
            }
        },
        _ => {
            issues.push("Invalid discriminator value. Expected 'anywhere' | 'directory'".into());
            None
        }
    }
}

/// `comments:post`: `PostCommentInputSchema` extended with `paths`, `pathsFrom`, `actingDeviceId`
/// and `actingAgentId`, each issue in the schema's order.
pub fn check(payload: Option<&Value>) -> Checked<Post> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string(fields, "itemId", &mut issues);
    let body = text_or(fields, "body", "", &mut issues);
    let attachment_ids = attachment_ids(fields, &mut issues);
    let mentions = match fields.get("mentions") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => strings_of(items, &mut issues),
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let pinned = flag(fields, "pinned", &mut issues);
    let parent_id = match fields.get("parentId") {
        None => Some(None),
        Some(_) => nullable_string(fields, "parentId", &mut issues),
    };
    let delivery = match fields.get("delivery") {
        None => Some(None),
        Some(Value::String(delivery)) if delivery == "now" || delivery == "next" => {
            Some(Some(delivery.clone()))
        }
        Some(_) => {
            issues.push("Invalid option: expected one of \"now\"|\"next\"".into());
            None
        }
    };
    let paths = paths(fields, &mut issues);
    let paths_from = paths_from(fields, &mut issues);
    let acting = acting(fields, &mut issues);
    let acting_agent_id = acting_agent(fields, &mut issues);
    let checked = (|| {
        Some(Post {
            item_id: item_id?,
            body: body?,
            attachment_ids: attachment_ids?,
            mentions: mentions?,
            pinned: pinned?,
            parent_id: parent_id?,
            delivery: delivery?,
            paths: paths?,
            paths_from: paths_from?,
            acting: acting?,
            acting_agent_id: acting_agent_id?,
        })
    })();
    done(checked, issues)
}

// ── What the handler asks that is not the store's ───────────────────

/// What the ported functions ask of the engine: `engine.notifyStateChange()`, made on the
/// supervisor; nothing else is unported here.
struct Engine<'a>(&'a dyn LiveSupervisor);

impl Unported for Engine<'_> {
    fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
        if function == "engine.notifyStateChange" {
            self.0.notify_state_change(None);
            return Ok(Value::Null);
        }
        panic!("{function} is not ported yet, and nothing answers it")
    }
}

/// The ported functions' [`Deps`] over `store` and `supervisor`, for `work`.
pub(super) fn with_deps<T>(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    work: impl FnOnce(Deps<'_>) -> T,
) -> T {
    let engine = Engine(supervisor);
    let unported = StoreUnported::new(store, &engine);
    work(Deps::new(store, &unported))
}

/// Why a post stopped: a call naming files that could not all be uploaded (an answer), or a throw.
enum Stop {
    Refused(String),
    Thrown(Thrown),
}

impl From<Thrown> for Stop {
    fn from(thrown: Thrown) -> Self {
        Stop::Thrown(thrown)
    }
}

fn thrown(message: impl Into<String>) -> Stop {
    Stop::Thrown(Thrown(message.into()))
}

// ── Files named by path (EO-700) ────────────────────────────────────

const COMMENT_LEAD: &str = "Nothing was posted";

/// `NO_DIRECTORY`.
const NO_DIRECTORY: &str = "this turn runs in no directory, so it has nowhere it may upload files from. A system agent may name only files inside the directory its turn runs in.";

/// `noDirectoryProblem(lead)`: with no lead (an item's files, W8 LA-1), the sentence alone.
fn no_directory_problem_led(lead: Option<&str>) -> String {
    match lead {
        Some(lead) => format!("{lead}: {NO_DIRECTORY}"),
        None => format!("This {}", &NO_DIRECTORY["this ".len()..]),
    }
}

/// `refusedWith(lead, reasons)`, with no lead the reasons alone.
fn refused_with_led(lead: Option<&str>, reasons: &[String]) -> String {
    match lead {
        Some(lead) => format!("{lead}. {}", reasons.join(" ")),
        None => reasons.join(" "),
    }
}

/// `checkAnywhere(path)`: whether one path names a file this caller may upload.
fn check_anywhere(path: &str) -> Option<String> {
    if !Path::new(path).is_absolute() {
        return Some(format!(
            "\"{path}\" is not an absolute path; name a file by its absolute path on the machine running EO."
        ));
    }
    let Ok(info) = std::fs::metadata(path) else {
        return Some(format!("\"{path}\" does not exist, or cannot be read."));
    };
    if info.is_dir() {
        return Some(format!(
            "\"{path}\" is a directory; only regular files can be attached."
        ));
    }
    if !info.is_file() {
        return Some(format!("\"{path}\" is not a regular file."));
    }
    if info.len() > crate::core::outbound::storage::MAX_ATTACHMENT_BYTES as u64 {
        return Some(format!(
            "\"{path}\" is larger than the 20 MB attachment limit."
        ));
    }
    None
}

/// `readAnywhere(path)`: the file read so that what is read is a regular file within the limit,
/// asked of the handle rather than of the name.
fn read_anywhere(path: &str) -> Result<Vec<u8>, String> {
    let changed = || format!("\"{path}\" changed while EO was reading it, so it was not uploaded.");
    let Ok(mut file) = std::fs::File::open(path) else {
        return Err(format!("\"{path}\" does not exist, or cannot be read."));
    };
    if !file.metadata().map_err(|_| changed())?.is_file() {
        return Err(changed());
    }
    let limit = crate::core::outbound::storage::MAX_ATTACHMENT_BYTES;
    let mut data = Vec::new();
    (&mut file)
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| changed())?;
    if data.len() > limit {
        return Err(format!(
            "\"{path}\" is larger than the 20 MB attachment limit."
        ));
    }
    Ok(data)
}

/// `checkUploadPaths(from, paths)`: every path checked before anything is read or written, every
/// reason said at once.
fn check_upload_paths(from: &PathsFrom, paths: &[String]) -> Result<(), String> {
    check_upload_paths_led(from, paths, Some(COMMENT_LEAD))
}

/// `checkUploadPaths(from, paths, lead)`: [`check_upload_paths`] opened with `lead`, or with
/// nothing (an item's files, W8 LA-1).
pub(super) fn check_upload_paths_led(
    from: &PathsFrom,
    paths: &[String],
    lead: Option<&str>,
) -> Result<(), String> {
    if from == &PathsFrom::Directory(None) {
        return Err(no_directory_problem_led(lead));
    }
    let mut reasons = Vec::new();
    for path in paths {
        match from {
            PathsFrom::Anywhere => reasons.extend(check_anywhere(path)),
            PathsFrom::Directory(directory) => {
                if let Err(reason) = check_run_file(directory.as_deref().unwrap_or_default(), path)
                {
                    reasons.push(reason);
                }
            }
        }
    }
    if paths
        .iter()
        .enumerate()
        .any(|(at, path)| paths[..at].contains(path))
    {
        reasons.push("The same path is named twice.".into());
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(refused_with_led(lead, &reasons))
    }
}

/// `checkCommentUploads(input, staged, attachmentStorage)`: the grant the door stamped, the count,
/// somewhere to keep them, and each path.
fn check_comment_uploads<'a>(
    input: &'a Post,
    paths: &[String],
    staged: usize,
    files: Option<&RunFileStore>,
) -> Result<&'a PathsFrom, Stop> {
    let Some(from) = &input.paths_from else {
        return Err(Stop::Refused(
            "Nothing was posted: files can be named by path only through EO's MCP servers. Attach a file in the app instead.".into(),
        ));
    };
    if staged + paths.len() > MAX_COMMENT_ATTACHMENTS {
        return Err(Stop::Refused(format!(
            "Nothing was posted: a comment may carry at most {MAX_COMMENT_ATTACHMENTS} files, and this one names {} by path and {staged} by attachment id.",
            paths.len()
        )));
    }
    if files.is_none() {
        return Err(Stop::Refused(
            "Nothing was posted: this installation has nowhere to keep a file.".into(),
        ));
    }
    check_upload_paths(from, paths).map_err(Stop::Refused)?;
    Ok(from)
}

/// `storeUploads(storage, from, paths)`: the checked paths copied into the store, or what was
/// stored taken back and the reason.
fn store_uploads(
    store: &Store,
    files: &RunFileStore,
    from: &PathsFrom,
    paths: &[String],
) -> Result<Vec<Value>, String> {
    store_uploads_led(store, files, from, paths, Some(COMMENT_LEAD))
}

/// `storeUploads(storage, from, paths, lead)`: [`store_uploads`] with its refusals opened with
/// `lead`, or with nothing (an item's files, W8 LA-1).
pub(super) fn store_uploads_led(
    store: &Store,
    files: &RunFileStore,
    from: &PathsFrom,
    paths: &[String],
    lead: Option<&str>,
) -> Result<Vec<Value>, String> {
    let mut records: Vec<Value> = Vec::new();
    for path in paths {
        let read = match from {
            PathsFrom::Anywhere => read_anywhere(path),
            PathsFrom::Directory(None) => {
                files.rollback(&records);
                return Err(no_directory_problem_led(lead));
            }
            PathsFrom::Directory(Some(directory)) => read_run_file(directory, path),
        };
        let data = match read {
            Ok(data) => data,
            Err(reason) => {
                files.rollback(&records);
                return Err(refused_with_led(lead, &[reason]));
            }
        };
        let media_type = media_type_for(path);
        let given = (media_type != "application/octet-stream").then_some(media_type);
        match files.store_imported(store, path, given, &data) {
            Ok(record) => records.push(record),
            Err(error) => {
                files.rollback(&records);
                return Err(refused_with_led(
                    lead,
                    &[format!("\"{path}\" could not be stored: {error}")],
                ));
            }
        }
    }
    Ok(records)
}

// ── Who wrote it ────────────────────────────────────────────────────

/// `humanAuthor(actingCaller(db, actingDeviceId))`: nobody named on a desktop (whose local person
/// must be there) or for the operator's key; a signed-in device's person by id.
fn human_author(store: &Store, acting: &Acting) -> Outcome<Value> {
    store.read(|connection| {
        let person = |id: &str| -> rusqlite::Result<Option<Value>> {
            Ok(first(
                connection,
                "SELECT id FROM people WHERE people.id = ?1",
                &[crate::core::store::sql::bound(id)],
            )?
            .map(|row| js(&row[0])))
        };
        match acting {
            Acting::Absent => match person(LOCAL_PERSON_ID)? {
                Some(_) => Ok(json!({ "type": "human" })),
                None => Err(crate::core::store::refuse(
                    "no local person row — migration 0077 creates it, so this database has not been migrated",
                )),
            },
            Acting::Operator => Ok(json!({ "type": "human" })),
            Acting::Device(device) => {
                let owner = first(
                    connection,
                    "SELECT person_id FROM devices WHERE devices.id = ?1",
                    &[crate::core::store::sql::bound(device)],
                )?;
                let found = match owner.map(|row| js(&row[0])) {
                    Some(Value::String(owner)) => person(&owner)?,
                    _ => None,
                };
                Ok(match found {
                    Some(id) => json!({ "type": "human", "personId": id }),
                    None => json!({ "type": "human" }),
                })
            }
        }
    })
}

// ── The delivery (EO-176, EO-558) ───────────────────────────────────

/// `agentOnRun(db, run)`: who a person was writing to, for the sentence saying what became of it.
fn agent_on_run(store: &Store, run: &Value) -> Outcome<String> {
    let Value::String(agent_id) = field(run, "agentId") else {
        return Ok("EO".into());
    };
    let name = store.read(|connection| {
        first(
            connection,
            "SELECT name FROM agents WHERE agents.id = ?1",
            &[crate::core::store::sql::bound(agent_id)],
        )
    })?;
    Ok(match name.map(|row| js(&row[0])) {
        Some(Value::String(name)) => name,
        _ => "That agent".into(),
    })
}

/// What one delivery is about.
pub(super) struct Message {
    pub(super) item_id: String,
    pub(super) comment_id: String,
    pub(super) body: String,
    pub(super) requested: String,
}

/// `deliverToLiveRun(db, engine, message)`: the comment handed to the agent working on the item
/// now, and an honest account of which turn ended up with it; `place` is `where`, `ticket` or
/// `conversation` (the assistant's chat, W8 C8a).
pub(super) async fn deliver_to_live_run(
    removal: &Removal,
    message: Message,
    place: &'static str,
) -> Outcome<Value> {
    let next_run = if place == "ticket" {
        "the next run on this ticket"
    } else {
        "the next turn in this conversation"
    };
    let requested = message.requested.clone();
    let queued =
        move |note: Value| json!({ "requested": requested, "outcome": "next", "note": note });
    // Not a module dry run: it speaks for nothing on the board (KAN-106).
    let active = runs::list_active_runs(&removal.store)?
        .as_array()
        .and_then(|runs| {
            runs.iter()
                .find(|run| {
                    field(run, "itemId") == message.item_id.as_str()
                        && field(run, "dryRun") != &Value::Bool(true)
                })
                .cloned()
        });
    let Some(active) = active else {
        return Ok(queued(if message.requested == "next" {
            Value::Null
        } else {
            json!(format!(
                "Nothing is running on this {place}, so there was no turn to say this into. It will be read by {next_run}."
            ))
        }));
    };

    let steering = removal.supervisor.steer_run(
        &text(field(&active, "id")),
        json!({ "commentId": message.comment_id, "body": message.body, "delivery": message.requested }),
    );
    // What the backend's answer means, whenever it comes: a steer that lands after the person
    // was answered still closes its mention exactly as one that landed before.
    let store = Rc::clone(&removal.store);
    let comment_id = message.comment_id.clone();
    let requested = message.requested.clone();
    let mut delivering: LocalFuture<Outcome<Value>> = Box::pin(async move {
        let result = steering.await;
        let result = result.as_str().unwrap_or_default();
        if result == "steered" {
            // Only the mention of the agent that has just been told: a `@user` one raises `!`
            // and is not this agent's to close; another agent's has not been delivered.
            if let Value::String(agent_id) = field(&active, "agentId") {
                comments::dismiss_open_mention_for_agent(&store, &comment_id, agent_id)?;
            }
            return Ok(json!({ "requested": requested, "outcome": "now", "note": null }));
        }
        let note = match result {
            "queued" => Value::Null,
            "unsupported" => json!(format!(
                "{} runs on a backend that cannot be spoken to mid-turn, so this was not delivered into the turn that is going. It will be read by {next_run}.",
                agent_on_run(&store, &active)?
            )),
            "no-live-run" => json!(format!(
                "That run has no live turn to say this into — it may still be starting up, or it may have just finished — so it will be read by {next_run}."
            )),
            _ => json!(format!(
                "{} had already finished the turn when this arrived, so it was not read by it. It will be read by {next_run}.",
                agent_on_run(&store, &active)?
            )),
        };
        Ok(json!({ "requested": requested, "outcome": "next", "note": note }))
    });

    // Bounded (EO-558): the comment is already the record, so the person is answered once the
    // wait is longer than a reply should take.
    let mut late = removal.supervisor.sleep(STEER_REPLY_WITHIN_MS);
    let first = std::future::poll_fn(|context| {
        if let Poll::Ready(answer) = delivering.as_mut().poll(context) {
            return Poll::Ready(Some(answer));
        }
        if late.as_mut().poll(context).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await;
    if let Some(answer) = first {
        return answer;
    }
    drop(late);
    let store = Rc::clone(&removal.store);
    let item_id = message.item_id.clone();
    let comment_id = message.comment_id.clone();
    removal.supervisor.spawn(Box::pin(async move {
        match delivering.await {
            // The screen the answer left behind shows the message as waiting.
            Ok(delivery) if field(&delivery, "outcome") == "now" => {
                store.push("items:changed", json!({ "itemId": item_id }));
            }
            Ok(_) => {}
            Err(Thrown(error)) => eprintln!(
                "[eo] delivering comment {comment_id} into its run failed after the reply: {error}"
            ),
        }
    }));
    Ok(json!({
        "requested": message.requested,
        "outcome": "pending",
        "note": if message.requested == "now" {
            json!(format!(
                "Still being passed to the turn that is running. If that turn ends before it is read, it will be read by {next_run}."
            ))
        } else {
            Value::Null
        },
    }))
}

// ── postHumanComment ────────────────────────────────────────────────

/// `postCommentCommand`: the comment posted, or, for a call naming files that could not all be
/// uploaded, nothing written and the reason why.
pub fn post(removal: Removal, input: Post) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        match post_human_comment(&removal, &input).await {
            Ok(posted) => Ok(posted),
            Err(Stop::Refused(problem)) => Ok(json!({
                "commentId": null,
                "resumedRun": false,
                "delivery": null,
                "problem": problem,
            })),
            Err(Stop::Thrown(error)) => Err(error),
        }
    })
}

/// `postHumanComment`: a person's comment, and the reply path that unblocks a parked run.
async fn post_human_comment(removal: &Removal, input: &Post) -> Result<Value, Stop> {
    let store = removal.store.as_ref();
    let supervisor = removal.supervisor.as_ref();
    let item_id = input.item_id.as_str();
    let attachment_ids = input.attachment_ids.clone().unwrap_or_default();
    let paths = input.paths.clone().unwrap_or_default();
    if js_trim(&input.body).is_empty() && attachment_ids.is_empty() && paths.is_empty() {
        return Err(thrown("A comment needs text or an attachment."));
    }
    let files = supervisor.attachments();
    if !attachment_ids.is_empty() && files.is_none() {
        return Err(thrown("Attachment storage is unavailable."));
    }

    let tokens: Vec<Value> = input.mentions.iter().map(|token| json!(token)).collect();
    let resolution = with_deps(store, supervisor, |deps| {
        resolve_and_validate_mentions(deps, &tokens)
    })?;
    if field(&resolution, "ok") != &Value::Bool(true) {
        return Err(thrown(text(field(&resolution, "error"))));
    }

    // The system agent writing on a trial item, standing in for the person (EO-585); anywhere
    // else its words go in as the person's (EO-514).
    let acting_agent_id = input.acting_agent_id.as_ref().map(|id| json!(id));
    let stand_in = with_deps(store, supervisor, |deps| {
        acting_agent_for(deps, acting_agent_id.as_ref())
    })?;
    if let Some(problem) = stand_in.get("problem") {
        return Err(thrown(text(problem)));
    }
    let agent = field(&stand_in, "agent").clone();
    // A reply under a stop on testing a draft is the person's answer to it (EO-586).
    if !agent.is_null() {
        let parent_id = input.parent_id.as_ref().map(|id| json!(id));
        let refusal = with_deps(store, supervisor, |deps| {
            agent_stop_answer_refusal(deps, Some(parent_id.as_ref().unwrap_or(&Value::Null)))
        })?;
        if let Value::String(refusal) = refusal {
            return Err(thrown(refusal));
        }
    }
    let on_trial = !agent.is_null()
        && store
            .read(|connection| items::get_item(connection, item_id))?
            .is_some_and(|item| !field(&item, "trialAt").is_null());
    let stand_in_agent = if on_trial { agent.clone() } else { Value::Null };

    // Files named by path, checked whole before anything is written.
    let upload_from = if paths.is_empty() {
        None
    } else {
        Some(check_comment_uploads(
            input,
            &paths,
            attachment_ids.len(),
            files.as_deref(),
        )?)
    };

    let comment_id = store.new_id();
    let prepared = match &files {
        Some(files) => files
            .prepare(store.now(), &attachment_ids)
            .map_err(thrown)?,
        None => Vec::new(),
    };
    let mut uploaded = Vec::new();
    if let (Some(from), Some(files)) = (upload_from, &files) {
        match store_uploads(store, files, from, &paths) {
            Ok(records) => uploaded = records,
            Err(problem) => {
                files.rollback(&prepared);
                return Err(Stop::Refused(problem));
            }
        }
    }
    let records: Vec<Value> = prepared.iter().chain(&uploaded).cloned().collect();
    let posting = (|| -> Outcome<Value> {
        let body = js_trim(&input.body);
        let (author, body) = if stand_in_agent.is_null() {
            (human_author(store, &input.acting)?, body.to_owned())
        } else {
            let act = if input.parent_id.as_deref().is_some_and(|id| !id.is_empty()) {
                "answered"
            } else {
                "wrote"
            };
            (
                json!({ "type": "agent", "agentId": field(&stand_in_agent, "id") }),
                with_on_your_behalf_note(body, act),
            )
        };
        comments::post_comment(
            store,
            &json!({
                "id": comment_id,
                "itemId": item_id,
                "author": author,
                "body": body,
                "mentions": field(&resolution, "targets"),
                "pinned": input.pinned,
                "attachmentRecords": records,
                // A reply is filed under the comment it answers (D-05).
                "parentId": input.parent_id,
            }),
        )
    })();
    let comment = match posting {
        Ok(comment) => comment,
        Err(error) => {
            if let Some(files) = &files {
                files.rollback(&records);
            }
            return Err(Stop::Thrown(error));
        }
    };
    if let Some(files) = &files {
        files.finish(&prepared);
    }

    // The delivery, after the record and never instead of it (EO-176).
    let delivery = match &input.delivery {
        None => Value::Null,
        Some(requested) => {
            deliver_to_live_run(
                removal,
                Message {
                    item_id: item_id.to_owned(),
                    comment_id: text(field(&comment, "id")),
                    body: text(field(&comment, "body")),
                    requested: requested.clone(),
                },
                "ticket",
            )
            .await?
        }
    };

    // The person's answer under a stop on testing a draft (EO-586), read here because only here
    // is it known to be the person's.
    if agent.is_null() {
        let discard = with_deps(store, supervisor, |deps| {
            answer_trial_stop(deps, files.is_some(), &comment)
        })?;
        if let Some(asked) = discard {
            let removal = removal.clone();
            let discarding =
                removals::discard_trial(removal.clone(), text(&asked.trial_pipeline_id));
            removal.supervisor.clone().spawn(Box::pin(async move {
                let discarded = discarding.await;
                let said = with_deps(&removal.store, removal.supervisor.as_ref(), |deps| {
                    trial_discarded(
                        deps,
                        &asked,
                        discarded.as_ref().map_err(|Thrown(error)| error.as_str()),
                    )
                });
                if let Err(Thrown(error)) = said {
                    eprintln!("[eo] the discard a person asked for could not be told: {error}");
                }
            }));
        }
    }

    // Checked after posting: the reply is what the run is waiting for. The latest run parked,
    // and the agent owed no other answer (KAN-29).
    let awaiting = with_deps(store, supervisor, |deps| {
        deps.ask("listAwaitingInputItemIds", Vec::new())
    })?;
    let awaiting = JsSet::of(&awaiting).has(&json!(item_id));
    let still_asking = !unanswered_questions(store, item_id)?.is_empty();
    let commented = field(&comment, "id").clone();
    if awaiting && !still_asking {
        // Started, not awaited: resuming runs an agent for minutes, and the person who pressed
        // Post is answered now.
        let resuming = supervisor.resume_item(item_id);
        let store = Rc::clone(&removal.store);
        let item = item_id.to_owned();
        supervisor.spawn(Box::pin(async move {
            let Err(Thrown(reason)) = resuming.await else {
                return;
            };
            eprintln!("[eo] resuming {item} after a reply failed: {reason}");
            // Invariant 8: nobody awaits this, so a comment is the only way the failure reaches
            // the person who replied.
            let said = comments::post_comment(
                &store,
                &json!({
                    "itemId": item,
                    "author": { "type": "engine" },
                    "kind": "note",
                    "body": format!("Could not pick this ticket back up after your reply: {reason}\n\nReply again to retry."),
                }),
            );
            if let Err(Thrown(error)) = said {
                eprintln!("[eo] the failed resume of {item} could not be told: {error}");
            }
        }));
        return Ok(
            json!({ "commentId": commented, "resumedRun": true, "delivery": delivery, "problem": null }),
        );
    }

    supervisor.notify_state_change(None);
    Ok(
        json!({ "commentId": commented, "resumedRun": false, "delivery": delivery, "problem": null }),
    )
}
