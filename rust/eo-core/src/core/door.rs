//! What the door asks of this installation's memory, answered by the core (rust/W8.md M1a):
//! `ipc/shellAnswers.ts`' `isReplica`, `isProjectReplica` and `sectionLock`, with
//! `managed/locks.ts`' `sectionLockFor` under the last.
//!
//! Until M1a a ported channel asked the backend ([`Writer::ask`]) whether this desktop is an
//! organisation's replica and whether a published section locks a write, because the answer was
//! in the backend's memory (`markReplica`). Under `core` it is the core's: the device record that
//! decides whose an item is lives on the core's actor (S12b), so the questions are answered there
//! ([`install`], `core.door.*`), and the link's ask of them goes to the core rather than over the
//! link ([`Answering`]). Without `core` the backend's device record holds the answer, and the
//! questions still go to it.
//!
//! The router's door ([`crate::router::Door`]) asks the lock through a writer ([`Locks`]), so the
//! one question has one answerer, whichever door the call came in by.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem};
use crate::core::record::record_role::project_moved_to_the_record;
use crate::core::store::sql::{bound, first, js, json_column};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::write::{Asked, Writer};
use crate::router::{Door, Locked};

/// The subsystem's name: `core.door.<question>`.
pub const NAME: &str = "door";

/// What the door asks that the core answers (`shellAnswers`' first three).
pub const QUESTIONS: [&str; 3] = ["isReplica", "isProjectReplica", "sectionLock"];

// ── `managed/locks.ts` ───────────────────────────────────────────────

/// What a lock reads out of a payload nothing has validated yet (`subjectPipeline`,
/// `subjectSkill`): a non-empty string under `key` of an object, and nothing otherwise, which
/// locks.
fn subject<'p>(payload: Option<&'p Value>, key: &str) -> &'p str {
    match payload.and_then(|payload| payload.get(key)) {
        Some(Value::String(named)) => named,
        _ => "",
    }
}

/// `publishedSectionRow(db, section)`: the section's newest publication, as `toView` reads it
/// (`publishedBy`, `publishedByName`, and the document parsed or null).
pub(crate) fn published_section_row(
    connection: &Connection,
    section: &str,
) -> rusqlite::Result<Option<(Value, Value, Value)>> {
    let Some(row) = first(
        connection,
        "SELECT published_by, published_by_name, document FROM published_sections \
         WHERE published_sections.section = ?1 ORDER BY published_sections.published_at DESC",
        &[bound(section)],
    )?
    else {
        return Ok(None);
    };
    let column = |index: usize| row.get(index).map_or(Value::Null, js);
    let document = match row.get(2) {
        Some(raw) => crate::core::record::configuration::document_of(&json_column(
            raw,
            "published_sections.document",
        )?),
        None => Value::Null,
    };
    Ok(Some((column(0), column(1), document)))
}

/// `skillHeldByTheRecord(db, skillId)` (EO-728): one of a project somebody moved, or one the
/// record's published packs section carries.
pub(crate) fn skill_held_by_the_record(
    connection: &Connection,
    skill_id: &str,
) -> rusqlite::Result<bool> {
    let Some(owner) = first(
        connection,
        "SELECT project_id FROM skills WHERE skills.id = ?1",
        &[bound(skill_id)],
    )?
    else {
        return Ok(false);
    };
    if let Some(rusqlite::types::Value::Text(project)) = owner.first()
        && project_moved_to_the_record(connection, project)?
    {
        return Ok(true);
    }
    let Some((_, _, document)) = published_section_row(connection, "packs")? else {
        return Ok(false);
    };
    let Some(skills) = document.get("skills").and_then(Value::as_array) else {
        return Ok(false);
    };
    // `documentOf` reads every skill through `SkillCopySchema`, and a document with one that fails
    // it is read as none, which holds nothing (`configuration::document_of` carries the skills as
    // stored, so the check is made here).
    if !skills
        .iter()
        .all(|skill| crate::ported::agents_writes::skill_copy(skill).is_some())
    {
        return Ok(false);
    }
    Ok(skills
        .iter()
        .any(|skill| skill.get("id") == Some(&Value::String(skill_id.to_owned()))))
}

/// `sectionLockFor(db, channel, payload)`: the lock (`{ locked, section, publishedBy }`) a
/// published section puts on this write, or `null`. Only a replica is locked (the record is where
/// an admin publishes); a pipeline this machine diverged stays writable through `pipeline:save`
/// (EO-331); restoring a skill the record holds is the record's to judge (EO-728).
pub fn section_lock_for(store: &Store, channel: &str, payload: Option<&Value>) -> Outcome<Value> {
    let sections =
        core_sections_rs::port::locked_sections_for(channel.to_owned()).map_err(Thrown)?;
    if sections.is_empty() || !store.is_replica(None) {
        return Ok(Value::Null);
    }
    let diverged_editable =
        core_suggestions_rs::port::editable_when_diverged(channel.to_owned()).map_err(Thrown)?;
    store.read(|connection| {
        let mine = diverged_editable
            && crate::core::channels::pipelines::suggestions::is_diverged(
                connection,
                subject(payload, "pipelineId"),
            )?;
        if channel == "skills:restoreVersion"
            && skill_held_by_the_record(connection, subject(payload, "id"))?
        {
            return Ok(Value::Null);
        }
        for section in &sections {
            if section == "pipelines" && mine {
                continue;
            }
            if let Some((by, name, _)) = published_section_row(connection, section)? {
                let published_by = if name.is_null() { by } else { name };
                return Ok(
                    json!({ "locked": true, "section": section, "publishedBy": published_by }),
                );
            }
        }
        Ok(Value::Null)
    })
}

/// `sectionLockedRefusal(lock)`: what a locked write is answered with, by every door.
pub fn section_locked_refusal(lock: Value) -> Outcome<Value> {
    let message = core_sections_rs::port::section_locked_message(lock.clone()).map_err(Thrown)?;
    Ok(
        json!({ "ok": false, "error": { "code": "section-locked", "message": message, "lock": lock } }),
    )
}

// ── `ipc/shellAnswers.ts` ────────────────────────────────────────────

/// `z.object({ <key>: z.string().nullable() })`, as `shellAnswers` parses an ask's arguments.
fn nullable_text<'a>(
    args: &'a Value,
    question: &str,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        other => Err(format!(
            "{question}: {key}: Invalid input: expected string, received {}",
            crate::ported::received(other)
        )),
    }
}

/// One of [`QUESTIONS`], answered over `store` (whose replica marker is the device record's) and
/// `projects` (the device record's `isProjectReplica`), as `shellAnswers` answers it.
pub fn answer(
    store: &Store,
    projects: &dyn Fn(Option<&str>) -> bool,
    question: &str,
    args: &Value,
) -> Result<Value, String> {
    match question {
        "isReplica" => Ok(Value::Bool(
            store.is_replica(nullable_text(args, question, "itemId")?),
        )),
        "isProjectReplica" => Ok(Value::Bool(projects(nullable_text(
            args,
            question,
            "projectId",
        )?))),
        "sectionLock" => {
            let Some(Value::String(channel)) = args.get("channel") else {
                return Err(format!(
                    "sectionLock: channel: Invalid input: expected string, received {}",
                    crate::ported::received(args.get("channel"))
                ));
            };
            // `payload: z.unknown()` is still a key zod wants there (`Writer::section_lock` sends
            // null for a call with none).
            let Some(payload) = args.get("payload") else {
                return Err(
                    "sectionLock: payload: Invalid input: expected nonoptional, received undefined"
                        .to_owned(),
                );
            };
            let lock = section_lock_for(store, channel, Some(payload)).map_err(|e| e.0)?;
            if lock.is_null() {
                return Ok(Value::Null);
            }
            section_locked_refusal(lock).map_err(|e| e.0)
        }
        other => Err(format!("the core's door has no answer to \"{other}\"")),
    }
}

/// `core.door.*`: [`QUESTIONS`], answered from the device record the supervisor installed.
struct DoorSubsystem {
    writer: Arc<Writer>,
}

impl Subsystem for DoorSubsystem {
    fn call(&self, core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        if !QUESTIONS.contains(&method) {
            return None;
        }
        let answered = match crate::core::record::device_record::installed() {
            Some(record) => {
                let store = crate::core::supervisor::install::store_on(core, &self.writer)
                    .with_replicas(record.replicas());
                answer(
                    &store,
                    &|project| record.is_project_replica(project),
                    method,
                    &args,
                )
            }
            // The seam stays loud: a core that owns `core` has a device record.
            None => Err(format!("the core has no device record to answer {method}")),
        };
        Some(Box::pin(std::future::ready(answered)))
    }
}

/// `door`, as [`crate::core::Config::subsystems`] takes it: installed with the supervisor, whose
/// device record it reads.
pub fn install(writer: Arc<Writer>) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |_core: &Rc<Core>| Rc::new(DoorSubsystem { writer }) as Rc<dyn Subsystem>),
    )
}

/// Where a link's ask of [`QUESTIONS`] goes once the core answers them: the core, when this
/// launch's core owns `core` ([`Answering::answer_with`]); the backend otherwise.
#[derive(Default)]
pub struct Answering(OnceLock<CoreHandle>);

impl Answering {
    /// From now on [`QUESTIONS`] are the core's.
    pub fn answer_with(&self, core: CoreHandle) {
        let _ = self.0.set(core);
    }

    /// The core's answer to `question`, or `None` when the backend answers it.
    pub fn ask(&self, question: &str, args: &Value) -> Option<Asked> {
        if !QUESTIONS.contains(&question) {
            return None;
        }
        let core = self.0.get()?;
        Some(core.call(&format!("core.{NAME}.{question}"), args.clone()))
    }

    /// What a ported write announced ([`Writer::effect`]: `notifyCommentPosted`,
    /// `notifyAssignmentAsked`, …), told to the core's own subscribers once the core owns `core`
    /// (rust/W8.md, LD-1). A ported write hands its effect to the backend, which applies it to
    /// its listeners and, relaying, tells the core nothing back; but under `core` the listeners
    /// that make the item's push (`announceItem`), queue the write for the record and wake the
    /// trial loop are the core's bus subscribers, so without this the screen missed the push the
    /// TypeScript's comment listener made, and a claim on a replica never reached the record.
    /// The one effect the backend does pass back is the engine's nudge (`stateChanged`, which it
    /// applies through the core's own `notifyStateChange`), so with a backend that one is not told
    /// twice. With no backend nothing else hears any of it.
    pub fn heard_write(&self, effect: &Value, backend: bool) {
        let Some(core) = self.0.get() else {
            return;
        };
        if backend && effect.get("kind").and_then(Value::as_str) == Some("stateChanged") {
            return;
        }
        core.heard(effect.clone());
    }
}

/// The router's door, asking the section lock as a ported write asks it ([`Writer::section_lock`]):
/// of the core under `core`, of the backend otherwise.
pub struct Locks(pub Arc<Writer>);

impl Door for Locks {
    fn section_lock(&self, channel: &str, payload: Option<&Value>) -> Locked {
        let writer = Arc::clone(&self.0);
        let channel = channel.to_owned();
        let payload = payload.cloned();
        Box::pin(async move { writer.section_lock(&channel, payload.as_ref()).await })
    }
}
