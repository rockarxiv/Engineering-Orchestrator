//! The skills repository on the core's store (rust/W7D.md, S10d): `db/repos/skillsRepo.ts`
//! (EO-105, EO-714, EO-728), `db/repos/skillProposalsRepo.ts`'s writes and reads (EO-483,
//! EO-512, EO-719), the held copies' telling (`skills/heldSkills.ts`) and the archiving of the
//! agent skills nobody loads (`skills/archival.ts`, EO-720, over `db/repos/skillUsageRepo.ts`).
//!
//! Invariant 11's account of skills is held here as the TypeScript holds it: skills are not the
//! tool surface, and agents may write them (EO-718), answerable through every write being a
//! version a person can restore — each write files one `skill_versions` row naming its author,
//! and that table is only ever inserted into — through a person's lock, which refuses every
//! author that is not a person (`lockRefusal`), and through the archiving of the agent skills no
//! run loads, which never takes a person's skill or a locked one.
//!
//! The rows a copy from the organisation's record writes are S12c's writers
//! ([`crate::core::record::replica_catalogues`]), called here by the names the drain and the
//! remote record ask; the person's own `skills:*` channels stay `ported::agents_writes`'s, whose
//! attachment write and slug allocation this module shares.
//!
//! Departure: the message saying a published section kept skills from being archived is written
//! to this machine's person through the local store, where the TypeScript hands it to the device
//! record's `sendMessage` (on the organisation's record, to each admin), as S10c's stuck notice is.

use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::memory::review_skills::SKILL_LOCKED_PROBLEM;
use crate::core::record::configuration::{field, given};
use crate::core::record::remote_record::js_text;
use crate::core::record::replica_catalogues as replica;
use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::unported::is_undefined;
use crate::ported::agents_writes::{self, Attachment, Ticked};

use super::{arg, nothing, or_undefined};

/// The names this module answers, each named as the TypeScript function it ports.
pub const PORTED: &[&str] = &[
    // skillsRepo.ts
    "getSkill",
    "getSkillBySlug",
    "listSkills",
    "listSkillVersions",
    "skillVersionOf",
    "skillOwner",
    "saveSkill",
    "archiveSkill",
    "upsertReplicaSkill",
    "holdSkillCopy",
    "releaseHeldSkillCopies",
    // agentAttachmentsRepo.ts
    "setAgentAttachment",
    // skills/heldSkills.ts
    "tellHeldSkillCopies",
    // skills/archival.ts
    "archiveUnusedSkills",
    // skillProposalsRepo.ts
    "recordSkillProposal",
    "decideSkillProposal",
    "listDiscardedSkillProposals",
    "skillProposalDiscarded",
];

/// The names here that write.
pub const WRITES: &[&str] = &[
    "saveSkill",
    "archiveSkill",
    "upsertReplicaSkill",
    "holdSkillCopy",
    "releaseHeldSkillCopies",
    "setAgentAttachment",
    "tellHeldSkillCopies",
    "archiveUnusedSkills",
    "recordSkillProposal",
    "decideSkillProposal",
];

/// `LOCAL_PERSON_ID`: this machine's person.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";
/// `HELD_SKILL_COPY_SOURCE`.
const HELD_SKILL_COPY_SOURCE: &str = "held_skill_copy";
/// `ARCHIVAL_HELD_SOURCE`.
const ARCHIVAL_HELD_SOURCE: &str = "skill_archival_held";
/// The sentence for an id this database has no skill under.
const NO_SUCH_SKILL: &str = "That skill no longer exists.";

/// An argument where it was given, `None` where it was left out or `undefined`.
fn given_arg(args: &[Value], index: usize) -> Option<&Value> {
    args.get(index).filter(|value| !is_undefined(value))
}

/// `now`, `Date.now()` where it was not given.
fn now_arg(store: &Store, args: &[Value], index: usize) -> Value {
    given_arg(args, index)
        .cloned()
        .unwrap_or_else(|| json!(store.now()))
}

/// `PERSON_SKILL_AUTHOR`, where no author was given.
fn author_arg(args: &[Value], index: usize) -> Value {
    given_arg(args, index)
        .cloned()
        .unwrap_or_else(|| json!({ "kind": "person" }))
}

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getSkill" => store.read(|c| get_skill(c, &js_text(arg(args, 0))).map(or_undefined)),
        "getSkillBySlug" => {
            store.read(|c| get_skill_by_slug(c, &js_text(arg(args, 0))).map(or_undefined))
        }
        "listSkills" => {
            store.read(|c| list_skills(c, arg(args, 0).as_bool() == Some(true)).map(Value::Array))
        }
        "listSkillVersions" => {
            store.read(|c| list_skill_versions(c, &js_text(arg(args, 0))).map(Value::Array))
        }
        "skillVersionOf" => store.read(|c| {
            skill_version_of(c, &js_text(arg(args, 0)), &js_text(arg(args, 1))).map(or_undefined)
        }),
        "skillOwner" => store.read(|c| skill_owner(c, &js_text(arg(args, 0))).map(or_undefined)),
        "saveSkill" => save_skill(
            store,
            arg(args, 0),
            &now_arg(store, args, 1),
            &author_arg(args, 2),
            given_arg(args, 3).unwrap_or(&Value::Null),
        ),
        "archiveSkill" => archive_skill(
            store,
            &js_text(arg(args, 0)),
            &now_arg(store, args, 1),
            &author_arg(args, 2),
            given_arg(args, 3).unwrap_or(&Value::Null),
        ),
        "upsertReplicaSkill" => upsert_replica_skill(store, arg(args, 0), given_arg(args, 1)),
        "holdSkillCopy" => {
            let at = now_arg(store, args, 3);
            let project = given_arg(args, 1).cloned().unwrap_or(Value::Null);
            nothing(store.write(|c| {
                replica::hold_skill_copy(
                    c,
                    arg(args, 0),
                    &project,
                    &js_text(arg(args, 2)),
                    at.as_i64().unwrap_or_default(),
                )
            }))
        }
        "releaseHeldSkillCopies" => release_held_skill_copies(store).map(|ids| json!(ids)),
        "setAgentAttachment" => set_agent_attachment(store, arg(args, 0), &now_arg(store, args, 1)),
        "tellHeldSkillCopies" => {
            tell_held_skill_copies(store, &now_arg(store, args, 0)).map(|told| json!(told))
        }
        "archiveUnusedSkills" => {
            let input = arg(args, 0);
            archive_unused_skills(
                store,
                &js_text(&input["projectId"]),
                input["reach"].as_str() == Some("global"),
                &input["ageing"],
                &|message: &Value| send_here(store, message),
            )
        }
        "recordSkillProposal" => record_skill_proposal(store, arg(args, 0)),
        "decideSkillProposal" => {
            decide_skill_proposal(store, &js_text(arg(args, 0)), arg(args, 1)).map(Value::Bool)
        }
        "listDiscardedSkillProposals" => {
            store.read(|c| list_discarded_skill_proposals(c, arg(args, 0)).map(Value::Array))
        }
        "skillProposalDiscarded" => store.read(|c| {
            skill_proposal_discarded(c, arg(args, 0), &js_text(arg(args, 1))).map(Value::Bool)
        }),
        _ => return None,
    })
}

// ── Reads ────────────────────────────────────────────────────────────

/// The skills a statement's `WHERE` and `ORDER BY` pick, each as `toSkill` reads it.
fn skills_where(
    connection: &Connection,
    rest: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!("SELECT {} FROM skills {rest}", replica::SKILL_COLUMNS),
        parameters,
    )?
    .iter()
    .map(|row| replica::skill_of(row))
    .collect()
}

/// `getSkill(db, id)`.
pub fn get_skill(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(replica::skill_here(connection, id)?.map(|(skill, _)| skill))
}

/// `getSkillBySlug(db, slug)`.
pub fn get_skill_by_slug(connection: &Connection, slug: &str) -> rusqlite::Result<Option<Value>> {
    Ok(
        skills_where(connection, "WHERE skills.slug = ?1", &[bound(slug)])?
            .into_iter()
            .next(),
    )
}

/// `listSkills(db, includeArchived)`: every skill by slug, the archived ones left out unless
/// asked for.
pub fn list_skills(
    connection: &Connection,
    include_archived: bool,
) -> rusqlite::Result<Vec<Value>> {
    let rows = skills_where(connection, "ORDER BY skills.slug ASC", &[])?;
    Ok(if include_archived {
        rows
    } else {
        rows.into_iter()
            .filter(|skill| skill["archivedAt"].is_null())
            .collect()
    })
}

/// `skillOwner(db, id)`: whose skill the row is.
pub fn skill_owner(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        "SELECT project_id, scope, updated_at FROM skills WHERE skills.id = ?1",
        &[bound(id)],
    )?
    .map(|row| json!({ "projectId": js(&row[0]), "scope": js(&row[1]), "updatedAt": js(&row[2]) })))
}

/// `SkillVersionActionSchema`'s values.
const VERSION_ACTIONS: [&str; 9] = [
    "create", "edit", "enable", "disable", "archive", "restore", "lock", "unlock", "sync",
];

const VERSION_COLUMNS: &str = "skill_versions.id, skill_versions.skill_id, skill_versions.action, \
     skill_versions.description, skill_versions.body, skill_versions.files, skill_versions.author_kind, \
     skill_versions.author_id, skill_versions.restored_from, skill_versions.report, skill_versions.created_at";

/// `toAuthor(kind, id)`: an author this build cannot read is the record's, never a person's.
fn to_author(kind: &Sql, id: &Sql) -> Value {
    let id = js(id);
    match (
        crate::core::store::sql::text(kind).as_deref(),
        id.is_string(),
    ) {
        (Some("person"), _) => json!({ "kind": "person" }),
        (Some("run"), true) => json!({ "kind": "run", "runId": id }),
        (Some("consolidation"), true) => {
            json!({ "kind": "consolidation", "consolidationId": id })
        }
        (Some("agent"), true) => json!({ "kind": "agent", "agentId": id }),
        (Some("eo"), _) => json!({ "kind": "eo" }),
        _ => json!({ "kind": "record" }),
    }
}

/// `toVersion(row)`.
fn to_version(row: &[Sql]) -> rusqlite::Result<Value> {
    let action = match crate::core::store::sql::text(&row[2]) {
        Some(action) if VERSION_ACTIONS.contains(&action.as_str()) => action,
        _ => "edit".to_owned(),
    };
    let report = json_column(&row[9], "skill_versions.report")?;
    Ok(json!({
        "id": js(&row[0]),
        "skillId": js(&row[1]),
        "action": action,
        "description": js(&row[3]),
        "body": js(&row[4]),
        "files": replica::to_files(&json_column(&row[5], "skill_versions.files")?),
        "author": to_author(&row[6], &row[7]),
        "restoredFrom": js(&row[8]),
        // One this build cannot read is shown as none, never as a wrong one.
        "report": agents_writes::copy_report(&report).unwrap_or(Value::Null),
        "createdAt": js(&row[10]),
    }))
}

/// `listSkillVersions(db, skillId)`: every write to one skill, newest first.
pub fn list_skill_versions(
    connection: &Connection,
    skill_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!(
            "SELECT {VERSION_COLUMNS} FROM skill_versions WHERE skill_versions.skill_id = ?1 \
             ORDER BY skill_versions.created_at DESC, skill_versions.id DESC"
        ),
        &[bound(skill_id)],
    )?
    .iter()
    .map(|row| to_version(row))
    .collect()
}

/// `skillVersionOf(db, skillId, versionId)`: one of a skill's versions, `None` where it is not.
pub fn skill_version_of(
    connection: &Connection,
    skill_id: &str,
    version_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        &format!("SELECT {VERSION_COLUMNS} FROM skill_versions WHERE skill_versions.id = ?1"),
        &[bound(version_id)],
    )?
    else {
        return Ok(None);
    };
    if js(&row[1]) != json!(skill_id) {
        return Ok(None);
    }
    to_version(&row).map(Some)
}

// ── Writes ───────────────────────────────────────────────────────────

/// `isAgentSkillAuthor(author)`: a run, a consolidation or an agent.
fn is_agent_author(author: &Value) -> bool {
    matches!(
        author["kind"].as_str(),
        Some("run" | "consolidation" | "agent")
    )
}

/// `lockRefusal(skill, author)`: a lock refuses every author that is not a person (EO-714).
fn lock_refusal(skill: &Value, author: &Value) -> Option<&'static str> {
    (skill["locked"] == json!(true) && author["kind"].as_str() != Some("person"))
        .then_some(SKILL_LOCKED_PROBLEM)
}

/// `appendVersion(db, skill, action, author, at, restoredFrom, report)`: the only writer of
/// `skill_versions` here, and it only inserts.
#[expect(clippy::too_many_arguments, reason = "appendVersion's own parameters")]
fn append_version(
    store: &Store,
    connection: &Connection,
    skill: &Value,
    action: &str,
    author: &Value,
    at: &Value,
    restored_from: &Value,
    report: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, \
         restored_from, report, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params_from_iter([
            bound(&store.new_id()),
            bind(&skill["id"]),
            bound(action),
            bind(&skill["description"]),
            bind(&skill["body"]),
            json_text(&skill["files"]),
            bind(&author["kind"]),
            bind(&replica::author_id_of(author)),
            bind(restored_from),
            json_text(report),
            bind(at),
        ]),
    )?;
    Ok(())
}

/// The row a write just made, read back: it is there, inside the write that made it.
fn read_back(connection: &Connection, id: &str) -> rusqlite::Result<Value> {
    get_skill(connection, id)?.ok_or_else(|| {
        rusqlite::Error::ToSqlConversionFailure(
            format!("the skill {id} went in its own write").into(),
        )
    })
}

/// `saveSkill(db, draft, now, author, report)`: a skill created or edited through
/// `readSkillDraft`, with its version filed — or the sentences saying why nothing was written.
pub fn save_skill(
    store: &Store,
    draft: &Value,
    now: &Value,
    author: &Value,
    report: &Value,
) -> Outcome<Value> {
    let read = core_schemas_skills_rs::port::read_skill_draft(draft.clone()).map_err(Thrown)?;
    if read["ok"] != json!(true) {
        return Ok(json!({ "ok": false, "problems": read["problems"] }));
    }
    let local_changed_at = store.now();
    store.write(|connection| {
        let existing = match given(draft, "id") {
            None => None,
            Some(id) => match get_skill(connection, &js_text(&id))? {
                Some(found) => Some(found),
                None => {
                    return Ok(json!({ "ok": false, "problems": [format!("No skill {}.", js_text(&id))] }));
                }
            },
        };
        if let Some(locked) = existing
            .as_ref()
            .and_then(|existing| lock_refusal(existing, author))
        {
            return Ok(json!({ "ok": false, "problems": [locked] }));
        }
        let name = read["name"].clone();
        let slug = match &read["slug"] {
            Value::String(asked) => {
                if let Some(holder) = get_skill_by_slug(connection, asked)?
                    && existing
                        .as_ref()
                        .is_none_or(|existing| existing["id"] != holder["id"])
                {
                    return Ok(json!({
                        "ok": false,
                        "problems": [format!("Another skill already uses the slug \"{asked}\".")],
                    }));
                }
                json!(asked)
            }
            _ => match &existing {
                Some(existing) => existing["slug"].clone(),
                None => {
                    let taken: Vec<String> = list_skills(connection, true)?
                        .iter()
                        .map(|skill| js_text(&skill["slug"]))
                        .collect();
                    json!(agents_writes::allocate_skill_slug(&js_text(&name), &taken))
                }
            },
        };
        let nullish = |key: &str| given(&read, key).filter(|value| !value.is_null());
        let scope = nullish("scope")
            .or_else(|| existing.as_ref().map(|existing| existing["scope"].clone()))
            .unwrap_or_else(|| json!({ "kind": "global" }));
        let disable_model_invocation = nullish("disableModelInvocation")
            .or_else(|| existing.as_ref().map(|existing| existing["disableModelInvocation"].clone()))
            .unwrap_or(Value::Bool(false));
        let enabled = nullish("enabled")
            .or_else(|| existing.as_ref().map(|existing| existing["enabled"].clone()))
            .unwrap_or(Value::Bool(true));
        let held_project = match &existing {
            Some(existing) => Some(
                replica::skill_here(connection, &js_text(&existing["id"]))?
                    .map_or(Value::Null, |(_, project)| project),
            ),
            None => None,
        };
        let project = replica::project_of_scope(
            connection,
            &scope,
            existing
                .as_ref()
                .zip(held_project.as_ref())
                .map(|(existing, project)| (&existing["scope"], project)),
        )?;
        let (scope_kind, scope_id) = replica::scope_columns(&scope);
        let values = [
            bind(&slug),
            bind(&name),
            bind(&read["description"]),
            bind(&read["body"]),
            json_text(&read["files"]),
            bind(&disable_model_invocation),
            bind(&enabled),
            bind(&scope_kind),
            bind(&scope_id),
            bind(&project),
            bind(now),
            Sql::Integer(local_changed_at),
        ];
        if let Some(existing) = &existing {
            let id = js_text(&existing["id"]);
            let mut parameters = values.to_vec();
            parameters.push(bound(&id));
            connection.execute(
                "UPDATE skills SET slug = ?1, name = ?2, description = ?3, body = ?4, files = ?5, \
                 disable_model_invocation = ?6, enabled = ?7, scope = ?8, scope_id = ?9, project_id = ?10, \
                 updated_at = ?11, local_changed_at = ?12 WHERE skills.id = ?13",
                rusqlite::params_from_iter(parameters),
            )?;
            let skill = read_back(connection, &id)?;
            append_version(store, connection, &skill, "edit", author, now, &Value::Null, report)?;
            return Ok(json!({ "ok": true, "skill": skill }));
        }
        // An agent's skill is the agent's from its first version (EO-714).
        let created_by = if is_agent_author(author) { "agent" } else { "person" };
        let id = store.new_id();
        let mut parameters = vec![bound(&id)];
        parameters.extend(values);
        parameters.push(bind(now));
        parameters.push(bound(created_by));
        connection.execute(
            "INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, \
             scope_id, project_id, updated_at, local_changed_at, created_at, archived_at, created_by, locked) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL, ?15, 0)",
            rusqlite::params_from_iter(parameters),
        )?;
        let skill = read_back(connection, &id)?;
        append_version(store, connection, &skill, "create", author, now, &Value::Null, report)?;
        Ok(json!({ "ok": true, "skill": skill }))
    })
}

/// `archiveSkill(db, id, at, author, report)`: `writeSkill`'s archive — the row archived and its
/// version filed in one transaction, or the sentence saying why nothing was written.
pub fn archive_skill(
    store: &Store,
    id: &str,
    at: &Value,
    author: &Value,
    report: &Value,
) -> Outcome<Value> {
    let local_changed_at = store.now();
    store
        .write(|connection| archive_in(store, connection, id, at, author, report, local_changed_at))
}

fn archive_in(
    store: &Store,
    connection: &Connection,
    id: &str,
    at: &Value,
    author: &Value,
    report: &Value,
    local_changed_at: i64,
) -> rusqlite::Result<Value> {
    let Some(existing) = get_skill(connection, id)? else {
        return Ok(json!({ "ok": false, "problem": NO_SUCH_SKILL }));
    };
    if let Some(locked) = lock_refusal(&existing, author) {
        return Ok(json!({ "ok": false, "problem": locked }));
    }
    connection.execute(
        "UPDATE skills SET archived_at = ?1, updated_at = ?1, local_changed_at = ?2 WHERE skills.id = ?3",
        rusqlite::params_from_iter([bind(at), Sql::Integer(local_changed_at), bound(id)]),
    )?;
    let skill = read_back(connection, id)?;
    append_version(
        store,
        connection,
        &skill,
        "archive",
        author,
        at,
        &Value::Null,
        report,
    )?;
    Ok(json!({ "ok": true, "skill": skill }))
}

/// `restoreSkillVersion(db, id, versionId, at, author)` (EO-714): `writeSkill`'s restore — the
/// version's description, body and files put back, the skill unarchived, and the version saying
/// so filed in one transaction; or the sentence saying why nothing was written (W8 C2's
/// `skills:restoreVersion`).
pub fn restore_skill_version(
    store: &Store,
    id: &str,
    version_id: &str,
    at: &Value,
    author: &Value,
) -> Outcome<Value> {
    let local_changed_at = store.now();
    store.write(|connection| {
        let Some(row) = first(
            connection,
            &format!("SELECT {VERSION_COLUMNS} FROM skill_versions WHERE skill_versions.id = ?1"),
            &[bound(version_id)],
        )?
        .filter(|row| js(&row[1]) == json!(id)) else {
            return Ok(json!({ "ok": false, "problem": "That version is not one of this skill's." }));
        };
        let version = to_version(&row)?;
        let Some(existing) = get_skill(connection, id)? else {
            return Ok(json!({ "ok": false, "problem": NO_SUCH_SKILL }));
        };
        if let Some(locked) = lock_refusal(&existing, author) {
            return Ok(json!({ "ok": false, "problem": locked }));
        }
        connection.execute(
            "UPDATE skills SET description = ?1, body = ?2, files = ?3, archived_at = NULL, updated_at = ?4, \
             local_changed_at = ?5 WHERE skills.id = ?6",
            rusqlite::params_from_iter([
                bind(&version["description"]),
                bind(&version["body"]),
                json_text(&version["files"]),
                bind(at),
                Sql::Integer(local_changed_at),
                bound(id),
            ]),
        )?;
        let skill = read_back(connection, id)?;
        append_version(
            store,
            connection,
            &skill,
            "restore",
            author,
            at,
            &version["id"],
            &Value::Null,
        )?;
        Ok(json!({ "ok": true, "skill": skill }))
    })
}

/// `setAgentAttachment(db, input, now)`: `ported::agents_writes`' write, answered as the
/// repository answers it.
pub fn set_agent_attachment(store: &Store, input: &Value, now: &Value) -> Outcome<Value> {
    let attachment = Attachment {
        agent_id: js_text(&input["agentId"]),
        server: input["kind"].as_str() == Some("mcpServer"),
        id: js_text(&input["id"]),
        attached: input["attached"] == json!(true),
    };
    let now = now.as_i64().unwrap_or_else(|| store.now());
    let stamped = store.now();
    let ticked = store
        .write(|connection| agents_writes::set_attachment(connection, &attachment, now, stamped))?;
    match ticked {
        Ticked::Refused(problem) => Ok(json!({ "ok": false, "problem": problem })),
        Ticked::Done(Ok((servers, skills))) => Ok(json!({
            "ok": true,
            "attachments": {
                "agentId": attachment.agent_id,
                "mcpServerIds": servers.iter().map(js).collect::<Vec<_>>(),
                "skillIds": skills.iter().map(js).collect::<Vec<_>>(),
            },
        })),
        Ticked::Done(Err(thrown)) => Err(Thrown(thrown)),
    }
}

// ── Copies from the record (EO-329, EO-513, EO-714) ──────────────────

/// `upsertReplicaSkill(db, skill, projectId)`: S12c's writer in a transaction of its own.
pub fn upsert_replica_skill(
    store: &Store,
    skill: &Value,
    project_id: Option<&Value>,
) -> Outcome<Value> {
    let now = store.now();
    let written = store.write(|connection| {
        replica::upsert_replica_skill_in(store.writer(), connection, skill, project_id, now)
    })?;
    Ok(match written {
        Ok(()) => json!({ "ok": true }),
        Err(problem) => json!({ "ok": false, "problem": problem }),
    })
}

/// A held copy, as `listHeldSkillCopies` reads it: one `SkillCopySchema` refuses is passed over.
struct Held {
    skill: Value,
    project_id: Value,
    problem: Value,
    told_at: Value,
}

/// `listHeldSkillCopies(db)`: every held copy, oldest first.
fn held_copies(connection: &Connection) -> rusqlite::Result<Vec<Held>> {
    let mut held = Vec::new();
    for row in all(
        connection,
        "SELECT copy, project_id, problem, told_at FROM held_skill_copies \
         ORDER BY held_skill_copies.held_at ASC, held_skill_copies.skill_id ASC",
        &[],
    )? {
        let copy = json_column(&row[0], "held_skill_copies.copy")?;
        if agents_writes::skill_copy(&copy).is_none() {
            continue;
        }
        held.push(Held {
            skill: copy,
            project_id: js(&row[1]),
            problem: js(&row[2]),
            told_at: js(&row[3]),
        });
    }
    Ok(held)
}

/// `releaseHeldSkillCopies(db)`: every held copy the lock no longer keeps out written, each in a
/// transaction of its own; the ids written.
pub fn release_held_skill_copies(store: &Store) -> Outcome<Vec<Value>> {
    let mut released = Vec::new();
    for held in store.read(held_copies)? {
        let project = (!held.project_id.is_null()).then_some(&held.project_id);
        let written = upsert_replica_skill(store, &held.skill, project)?;
        if written["ok"] == json!(true) {
            released.push(held.skill["id"].clone());
        }
    }
    Ok(released)
}

/// `tellHeldSkillCopies(db, at)`: one message to this machine's person per copy a lock kept out
/// and nobody was told of, marked told in the transaction that writes it; how many were told.
pub fn tell_held_skill_copies(store: &Store, at: &Value) -> Outcome<i64> {
    let mut told = 0;
    for held in store.read(held_copies)? {
        if !held.told_at.is_null() {
            continue;
        }
        let project = store.read(|connection| held_project_of(connection, &held))?;
        let id = js_text(&held.skill["id"]);
        store.begin()?;
        let made = (|| -> Outcome<()> {
            crate::core::store::messages::send_message(
                store,
                &json!({
                    "recipientId": LOCAL_PERSON_ID,
                    "projectId": project,
                    "source": HELD_SKILL_COPY_SOURCE,
                    "body": held.problem,
                }),
                Some(at),
            )?;
            store.write(|connection| {
                connection.execute(
                    "UPDATE held_skill_copies SET told_at = ?1 WHERE held_skill_copies.skill_id = ?2",
                    rusqlite::params_from_iter([bind(at), bound(&id)]),
                )?;
                Ok(())
            })
        })();
        store.end(made.is_ok())?;
        made?;
        told += 1;
    }
    Ok(told)
}

/// `projectOf(db, held)`: the project a held copy is about, where it is kept on this machine.
fn held_project_of(connection: &Connection, held: &Held) -> rusqlite::Result<Value> {
    let mut project = held.project_id.clone();
    if project.is_null() {
        let locked = match get_skill(connection, &js_text(&held.skill["id"]))? {
            Some(locked) => Some(locked),
            None => get_skill_by_slug(connection, &js_text(&held.skill["slug"]))?,
        };
        project = match locked {
            Some(locked) => skill_owner(connection, &js_text(&locked["id"]))?
                .map_or(Value::Null, |owner| owner["projectId"].clone()),
            None => Value::Null,
        };
    }
    if project.is_null()
        || crate::core::record::record_role::project_moved_to_the_record(
            connection,
            &js_text(&project),
        )?
    {
        return Ok(Value::Null);
    }
    Ok(project)
}

// ── Section locks (`managed/locks.ts`) ───────────────────────────────

/// `sectionLockFor(db, channel)` for the channels a skill write is asked under — `skills:save`,
/// `skills:archive` (the packs section) and `agentAttachments:set` (the agents section) — none of
/// which a divergence or the record steps over: the section's newest publication where this
/// desktop is an organisation's replica. `None` for any other channel, which is not answered
/// here.
pub fn section_lock_for(store: &Store, channel: &str) -> Option<Outcome<Value>> {
    let section = match channel {
        "skills:save" | "skills:archive" => "packs",
        "agentAttachments:set" => "agents",
        _ => return None,
    };
    if !store.is_replica(None) {
        return Some(Ok(Value::Null));
    }
    Some(store.read(|connection| {
        Ok(first(
            connection,
            "SELECT published_by, published_by_name FROM published_sections WHERE published_sections.section = ?1 \
             ORDER BY published_sections.published_at DESC",
            &[bound(section)],
        )?
        .map_or(Value::Null, |row| {
            let by = match js(&row[1]) {
                Value::Null => js(&row[0]),
                name => name,
            };
            json!({ "locked": true, "section": section, "publishedBy": by })
        }))
    }))
}

// ── Archiving the agent skills nobody loads (`skills/archival.ts`) ───

/// `skillsGivenToRunsInFlight(db)`: the skills a run that has not settled was given.
fn skills_given_to_runs_in_flight(connection: &Connection) -> rusqlite::Result<HashSet<String>> {
    Ok(all(
        connection,
        "with deliveries as materialized (select run_id, payload from run_events where type = 'skills_delivered'), \
         settled as materialized (select run_id from run_events where type = 'skills_settled') \
         select distinct given.value as \"id\" from deliveries d join json_each(d.payload, '$.skillIds') given \
         where d.run_id not in (select run_id from settled)",
        &[],
    )?
    .iter()
    .map(|row| js_text(&js(&row[0])))
    .collect())
}

/// The live skills of the project's reach due to be archived now, each with the runs it was
/// given without a load.
fn due_skills(
    connection: &Connection,
    project_id: &str,
    global_only: bool,
    ageing: &Value,
) -> Outcome<Vec<(Value, i64)>> {
    let usage = crate::ported::agents::skill_usage(connection)
        .map_err(|error| Thrown(error.to_string()))?;
    let in_flight =
        skills_given_to_runs_in_flight(connection).map_err(|error| Thrown(error.to_string()))?;
    let mut due = Vec::new();
    for skill in list_skills(connection, false).map_err(|error| Thrown(error.to_string()))? {
        let id = js_text(&skill["id"]);
        let used = usage.get(&id).cloned().unwrap_or_default();
        if in_flight.contains(&id)
            || !core_schemas_skills_rs::port::skill_due_for_archive(
                skill.clone(),
                used.to_json(),
                ageing.clone(),
            )
            .map_err(Thrown)?
        {
            continue;
        }
        let owner = skill_owner(connection, &id)
            .map_err(|error| Thrown(error.to_string()))?
            .map_or(Value::Null, |owner| owner["projectId"].clone());
        if owner.is_null() || (!global_only && owner == json!(project_id)) {
            due.push((skill, used.deliveries_since_load()));
        }
    }
    Ok(due)
}

/// `sendMessage(db, message)` as `archiveUnusedSkills` sends one by default: to this machine's
/// person, answered as `MessageSendAnswer`.
pub fn send_here(store: &Store, message: &Value) -> Outcome<Value> {
    let sent = crate::core::store::messages::send_message(store, message, None)?;
    Ok(json!({ "ok": true, "messages": [sent] }))
}

/// `archiveUnusedSkills({ db, projectId, reach, ageing, sendMessage })` (EO-720): the agent-written,
/// unlocked skills given to `archiveAfterRuns` runs in a row without a load archived, each its own
/// version authored by EO saying after how many runs (EO-728), in one transaction; or, where a
/// published section keeps skill writes on the record, nothing archived and that said once in a
/// message about the project (EO-727). `global_only` is the reach `archiveReachOf` gives a
/// desktop for a project it moved to the record.
pub fn archive_unused_skills(
    store: &Store,
    project_id: &str,
    global_only: bool,
    ageing: &Value,
    send: &dyn Fn(&Value) -> Outcome<Value>,
) -> Outcome<Value> {
    match archive_pass(store, project_id, global_only, ageing)? {
        Pass::Done(answer) => Ok(answer),
        Pass::Tell(telling) => {
            let sent = send(&telling.message);
            told(store, telling, sent)
        }
    }
}

/// [`archive_unused_skills`] with a `sendMessage` that waits on its answer: the device record's,
/// which sends a message about a project somebody moved to the organisation's record there
/// (`record.sendMessage`, EO-726; W8 LB-3).
pub async fn archive_unused_skills_sending(
    store: &Store,
    project_id: &str,
    global_only: bool,
    ageing: &Value,
    send: &dyn Fn(&Value) -> crate::core::supervisor::seams::LocalFuture<Outcome<Value>>,
) -> Outcome<Value> {
    match archive_pass(store, project_id, global_only, ageing)? {
        Pass::Done(answer) => Ok(answer),
        Pass::Tell(telling) => {
            let sent = send(&telling.message).await;
            told(store, telling, sent)
        }
    }
}

/// What a pass comes to short of the message it may send: its answer, or the refusal to say.
enum Pass {
    Done(Value),
    Tell(Telling),
}

/// `tellRefusal`'s message, and what is remembered once it is sent.
struct Telling {
    project_id: String,
    problem: String,
    message: Value,
    ids: Vec<Value>,
}

/// `archiveUnusedSkills` up to the message it may send.
fn archive_pass(
    store: &Store,
    project_id: &str,
    global_only: bool,
    ageing: &Value,
) -> Outcome<Pass> {
    let due =
        store.read(|connection| Ok(due_skills(connection, project_id, global_only, ageing)))??;
    if due.is_empty() {
        return Ok(Pass::Done(json!({ "archived": [] })));
    }
    if let Some(lock) = section_lock_for(store, "skills:archive").transpose()?
        && !lock.is_null()
    {
        return tell_refusal(store, project_id, &due, &lock);
    }
    let local_changed_at = store.now();
    let archived = store.write(|connection| {
        let mut written = Vec::new();
        for (skill, runs_without_load) in &due {
            let at = json!(store.now());
            let result = archive_in(
                store,
                connection,
                &js_text(&skill["id"]),
                &at,
                &json!({ "kind": "eo" }),
                &json!({ "kind": "unused", "runsWithoutLoad": runs_without_load }),
                local_changed_at,
            )?;
            if result["ok"] == json!(true) {
                written.push(result["skill"].clone());
            }
        }
        Ok(written)
    })?;
    if !archived.is_empty() {
        store.push("config:changed", json!({}));
    }
    Ok(Pass::Done(json!({ "archived": archived })))
}

/// `refusalToldKey(projectId)`.
fn refusal_told_key(project_id: &str) -> String {
    format!("skills.archiveRefusalTold.{project_id}")
}

/// `tellRefusal(input, due, lock)`: the published section that kept due skills from being
/// archived, said once for these skills, remembered as told only once the message is written.
fn tell_refusal(
    store: &Store,
    project_id: &str,
    due: &[(Value, i64)],
    lock: &Value,
) -> Outcome<Pass> {
    let by = match &lock["publishedBy"] {
        Value::Null => String::new(),
        by if !eo_js::Js::of(by).truthy() => String::new(),
        by => format!(" ({})", js_text(by)),
    };
    let problem = format!(
        "Your organisation has published the {} section{by}, so skills are changed there and EO archived nothing here.",
        js_text(&lock["section"])
    );
    let key = refusal_told_key(project_id);
    let told: HashSet<String> = store
        .read(|connection| super::settings::get_setting(connection, &key, &json!([])))?
        .as_array()
        .map(|ids| ids.iter().map(js_text).collect())
        .unwrap_or_default();
    if due
        .iter()
        .all(|(skill, _)| told.contains(&js_text(&skill["id"])))
    {
        return Ok(Pass::Done(
            json!({ "archived": [], "told": false, "problem": problem }),
        ));
    }
    let one = due.len() == 1;
    let which = if one {
        "An agent-written skill is".to_owned()
    } else {
        format!("{} agent-written skills are", due.len())
    };
    let mut lowered = problem.clone();
    if let Some(first) = lowered.chars().next() {
        let rest = &problem[first.len_utf8()..];
        lowered = format!("{}{rest}", first.to_lowercase());
    }
    let mut lines = vec![
        format!(
            "{which} due to be archived — given to runs in a row without one of them loading {} — but {lowered}",
            if one { "it" } else { "them" }
        ),
        String::new(),
    ];
    lines.extend(due.iter().map(|(skill, _)| {
        format!(
            "- **{}** (`{}`)",
            js_text(&skill["name"]),
            js_text(&skill["slug"])
        )
    }));
    lines.push(String::new());
    lines.push(format!(
        "{} still delivered. An admin can archive {} where the section is published.",
        if one { "It is" } else { "They are" },
        if one { "it" } else { "them" }
    ));
    Ok(Pass::Tell(Telling {
        project_id: project_id.to_owned(),
        problem,
        message: json!({
            "recipientId": LOCAL_PERSON_ID,
            "projectId": project_id,
            "source": ARCHIVAL_HELD_SOURCE,
            "body": lines.join("\n"),
        }),
        ids: due.iter().map(|(skill, _)| skill["id"].clone()).collect(),
    }))
}

/// The rest of `tellRefusal`: the skills remembered as told only once the message is written.
fn told(store: &Store, telling: Telling, sent: Outcome<Value>) -> Outcome<Value> {
    let Telling {
        project_id,
        problem,
        ids,
        ..
    } = telling;
    let sent = sent.unwrap_or_else(|Thrown(problem)| json!({ "ok": false, "problem": problem }));
    if sent["ok"] != json!(true) {
        return Ok(json!({
            "archived": [],
            "told": false,
            "problem": format!(
                "{problem} The message saying so could not be sent, and the next pass will try again: {}",
                js_text(&sent["problem"])
            ),
        }));
    }
    super::settings::set_setting(store, &refusal_told_key(&project_id), &Value::Array(ids))?;
    Ok(json!({ "archived": [], "told": true, "problem": problem }))
}

// ── Skill proposals (`skillProposalsRepo.ts`) ────────────────────────

const PROPOSAL_COLUMNS: &str = "id, consolidation_id, scope_kind, scope_id, kind, target_slug, target_skill_id, slug, \
     name, description, body, evidence_entry_ids, evidence_item_ids, covering_entry_ids, fingerprint, status, \
     unsaveable, comment_id, skill_id, moved_entry_ids, created_at, decided_at";

/// `toRecord(row)`.
fn to_record(row: &[Sql]) -> rusqlite::Result<Value> {
    let column =
        |index: usize, name: &str| json_column(&row[index], &format!("skill_proposals.{name}"));
    let kind = if js(&row[4]) == json!("improvement") {
        "improvement"
    } else {
        "new"
    };
    Ok(json!({
        "id": js(&row[0]),
        "consolidationId": js(&row[1]),
        "scope": { "kind": js(&row[2]), "id": js(&row[3]) },
        "kind": kind,
        "targetSlug": js(&row[5]),
        "targetSkillId": js(&row[6]),
        "slug": js(&row[7]),
        "name": js(&row[8]),
        "description": js(&row[9]),
        "body": js(&row[10]),
        "evidenceEntryIds": column(11, "evidence_entry_ids")?,
        "evidenceItemIds": column(12, "evidence_item_ids")?,
        "coveringEntryIds": column(13, "covering_entry_ids")?,
        "fingerprint": js(&row[14]),
        "status": js(&row[15]),
        "unsaveable": js(&row[16]),
        "commentId": js(&row[17]),
        "skillId": js(&row[18]),
        "movedEntryIds": column(19, "moved_entry_ids")?,
        "createdAt": js(&row[20]),
        "decidedAt": js(&row[21]),
    }))
}

/// `recordSkillProposal(db, input)`: a proposal as it was posted, open and undecided.
pub fn record_skill_proposal(store: &Store, input: &Value) -> Outcome<Value> {
    let id = match given(input, "id") {
        Some(id) => js_text(&id),
        None => store.new_id(),
    };
    let scope = field(input, "scope");
    store.write(|connection| {
        connection.execute(
            &format!(
                "INSERT INTO skill_proposals ({PROPOSAL_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, \
                 ?12, ?13, ?14, ?15, 'open', ?16, ?17, NULL, '[]', ?18, NULL)"
            ),
            rusqlite::params_from_iter([
                bound(&id),
                bind(&field(input, "consolidationId")),
                bind(&field(&scope, "kind")),
                bind(&field(&scope, "id")),
                bind(&field(input, "kind")),
                bind(&field(input, "targetSlug")),
                bind(&field(input, "targetSkillId")),
                bind(&field(input, "slug")),
                bind(&field(input, "name")),
                bind(&field(input, "description")),
                bind(&field(input, "body")),
                json_text(&field(input, "evidenceEntryIds")),
                json_text(&field(input, "evidenceItemIds")),
                json_text(&field(input, "coveringEntryIds")),
                bind(&field(input, "fingerprint")),
                bind(&field(input, "unsaveable")),
                bind(&field(input, "commentId")),
                bind(&field(input, "createdAt")),
            ]),
        )?;
        let row = first(
            connection,
            &format!("SELECT {PROPOSAL_COLUMNS} FROM skill_proposals WHERE id = ?1"),
            &[bound(&id)],
        )?
        .unwrap_or_default();
        to_record(&row)
    })
}

/// `decideSkillProposal(db, id, decision)`: only an open proposal is decided; whether this call
/// decided it.
pub fn decide_skill_proposal(store: &Store, id: &str, decision: &Value) -> Outcome<bool> {
    let nullish = |key: &str, fallback: Value| match given(decision, key) {
        None | Some(Value::Null) => fallback,
        Some(found) => found,
    };
    store.write(|connection| {
        Ok(connection.execute(
            "UPDATE skill_proposals SET status = ?1, decided_at = ?2, skill_id = ?3, moved_entry_ids = ?4 \
             WHERE (skill_proposals.id = ?5 AND skill_proposals.status = 'open')",
            rusqlite::params_from_iter([
                bind(&field(decision, "status")),
                bind(&field(decision, "now")),
                bind(&nullish("skillId", Value::Null)),
                json_text(&nullish("movedEntryIds", json!([]))),
                bound(id),
            ]),
        )? == 1)
    })
}

/// `listDiscardedSkillProposals(db, scope)`: one per slug, with the description it was last
/// discarded with, newest first.
pub fn list_discarded_skill_proposals(
    connection: &Connection,
    scope: &Value,
) -> rusqlite::Result<Vec<Value>> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for row in all(
        connection,
        "SELECT slug, description FROM skill_proposals WHERE (skill_proposals.scope_kind = ?1 AND \
         skill_proposals.scope_id = ?2 AND skill_proposals.status = 'discarded') \
         ORDER BY skill_proposals.decided_at DESC, skill_proposals.id DESC",
        &[bind(&field(scope, "kind")), bind(&field(scope, "id"))],
    )? {
        if seen.insert(js_text(&js(&row[0]))) {
            found.push(json!({ "slug": js(&row[0]), "description": js(&row[1]) }));
        }
    }
    Ok(found)
}

/// `skillProposalDiscarded(db, scope, slug)`: whether a person discarded a proposal with this
/// scope and slug.
pub fn skill_proposal_discarded(
    connection: &Connection,
    scope: &Value,
    slug: &str,
) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT id FROM skill_proposals WHERE (skill_proposals.scope_kind = ?1 AND skill_proposals.scope_id = ?2 \
         AND skill_proposals.status = 'discarded' AND skill_proposals.slug = ?3)",
        &[bind(&field(scope, "kind")), bind(&field(scope, "id")), bound(slug)],
    )?
    .is_some())
}
