//! `items:update` whole, answered by the core where no Node backend is spawned (rust/W8.md LF-2):
//! `updateItemCommand`, `updateItemFields` and `updateItemText` (`ipc/itemAttachmentCommands.ts`,
//! `ipc/domainCommands.ts`), every field the contract's payload carries.
//!
//! - The text: title, body and priority (`updateItem`).
//! - The type (`resolveItemType`, first and before every other refusal), the acceptance criteria
//!   (`criteriaEditFor`: either door, `acceptanceCriteria` or the type's criteria field in `spec`,
//!   under either type's name; tidied; refused when sent twice, empty, on an item mirroring an
//!   issue, or by `refuseIfUntouchable`, with `missing-criteria` only when supplying them is the
//!   whole of the call), and the type's other spec fields (`refuseIfUntouchable`'s `content`),
//!   the merged spec held to the shape the item will have (`specIssues`, `missingSpecFields`).
//! - The base branch, the existing branch, the Reference and the reviewers (`judgeBranchFieldEdit`,
//!   `judgeReferenceEdit`, `judgeReviewersEdit`), merged into the `git` extension, whose row goes
//!   where nothing git-shaped is left.
//! - What it waits for (`judgeDependencyChange` and `applyDependencyChange`, one comment saying who
//!   asked; on an item the organisation's record holds, asked of the record with nothing else,
//!   `record.changeDependencies`, through the core's device record: [`DependencyRecord`]).
//! - The installed packs' own fields, through [`crate::pack::Pack::item_update`], run where the
//!   TypeScript runs `applyJiraEdit` (after every refusal but the spec's), EO's notes posted, and
//!   the pack's loop kicked after the write ([`crate::ported::write::Writer::kicker`]).
//! - Files: named by path under the grant the MCP door stamped (`checkItemUploads`,
//!   `storeItemUploads`) and removed by id (one of this item's own, never a comment's), written in
//!   one transaction with the text, which a refused text takes back whole, bytes included.
//! - Who may edit: a door that stamped who asked, on a step that waits on a group, is the
//!   organisation server's (`refusedOnGroupStep`, a throw here as in `records::files`); on a
//!   record's copy, `refusedEditOnReplica`, which may say so on the thread.
//!
//! No field moves the item (invariant 1): nothing here writes `items.step_id`, as nothing in the
//! TypeScript's update does. Parity: `apps/desktop/src/main/shell/ported.itemsUpdate.test.ts`
//! records `apps/shell/tests/fixtures/ported-items-update.json`, replayed by
//! `apps/shell/tests/ported/items_update.rs`.
//!
//! Handed back (and so refused where no backend is spawned): a pack's field whose value the pack
//! cannot read (`Pack::item_update` answering `None`), which only the backend's zod words.

use std::rc::Rc;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::comments::PathsFrom;
use super::identity::people::{Acting, acting_caller, signed_in_person_id};
use super::making::submit::{
    add_item_attachments, check_item_uploads, paths_from_of, store_item_uploads,
};
use super::pipelines::payload::{array, non_empty, nullable, object, optional, string};
use super::records::files::{remove_managed, waits_on_a_group};
use crate::core::output_schemas::zod::{Check, Node, NumberCheck, Unread, parse_payload};
use crate::core::roles::dependency_change::{
    apply_dependency_change, dependency_change_header, judge_dependency_change,
    summarise_dependency_change,
};
use crate::core::roles::discussion_apply::{jira_state_of, missing_spec_fields, reference_problem};
use crate::core::roles::guards::refuse_if_untouchable;
use crate::core::roles::intake::{ItemType, resolve_item_type};
use crate::core::roles::item_dependencies::asks_for_dependency_change;
use crate::core::roles::reads::step_for_item;
use crate::core::roles::spec_issues::{format_issues, spec_issues};
use crate::core::store::sql::{bind, bound, first, json_column, json_text};
use crate::core::store::{Fired, Outcome, Store, Thrown, comments, runs};
use crate::core::supervisor::run_attachments::RunFileStore;
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::js_trim;

/// The channel.
pub const CHANNEL: &str = "items:update";

const NO_ITEM: &str = "That ticket no longer exists.";

/// `record.changeDependencies(request)`: a record-held item's edges, judged and written on the
/// organisation's record (EO-600).
pub trait DependencyRecord {
    fn change_dependencies(&self, request: Value) -> LocalFuture<Outcome<Value>>;
}

/// The core's device record, where one is installed on this thread.
pub struct InstalledRecord;

impl DependencyRecord for InstalledRecord {
    fn change_dependencies(&self, request: Value) -> LocalFuture<Outcome<Value>> {
        Box::pin(async move {
            let Some(record) = crate::core::record::device_record::installed() else {
                return Err(Thrown(
                    "an item the organisation's record holds, with no record to ask".into(),
                ));
            };
            record.change_dependencies(&request).await
        })
    }
}

/// What an edit is answered with: the store, the files' home, the record, and the packs.
pub struct Editing {
    pub store: Rc<Store>,
    pub files: Option<Rc<RunFileStore>>,
    pub record: Rc<dyn DependencyRecord>,
    pub packs: Vec<&'static dyn crate::pack::Pack>,
}

/// What an edit came to: the envelope, or the payload handed back to the backend whole.
pub enum Answered {
    Envelope(Value),
    HandBack,
}

// ── The payload ─────────────────────────────────────────────────────

/// `items:update`'s schema, the installed packs' fields read after `spec` as each pack says zod
/// reads them ([`crate::pack::Pack::item_update_field_kind`]).
fn schema(packs: &[&'static dyn crate::pack::Pack]) -> Node {
    let mut shape: Vec<(&str, Node)> = vec![
        (
            "actingDeviceId",
            optional(nullable(Node::String(vec![Check::Max(100.0)]))),
        ),
        ("itemId", string()),
        ("title", optional(non_empty())),
        ("body", optional(string())),
        (
            "priority",
            optional(Node::Number(vec![NumberCheck::Int, NumberCheck::Gte(0.0)])),
        ),
        ("type", optional(non_empty())),
        ("acceptanceCriteria", optional(array(string()))),
        (
            "spec",
            optional(Node::KeyedRecord(
                vec![Check::Min(1.0)],
                Box::new(Node::Unknown),
            )),
        ),
    ];
    for pack in packs {
        for field in pack.item_update_fields() {
            if !shape.iter().any(|(name, _)| name == field) {
                let read = match pack.item_update_field_kind(field) {
                    crate::pack::UpdateFieldKind::Unknown => Node::Unknown,
                    crate::pack::UpdateFieldKind::NullableString => nullable(string()),
                    crate::pack::UpdateFieldKind::Boolean => Node::Boolean,
                };
                shape.push((field, optional(read)));
            }
        }
    }
    shape.extend([
        ("baseBranch", optional(nullable(string()))),
        ("existingBranch", optional(nullable(string()))),
        ("reference", optional(nullable(string()))),
        ("reviewers", optional(nullable(array(string())))),
        (
            "addDependsOn",
            optional(array(super::making::payload::dependency_on_item())),
        ),
        ("removeDependsOn", optional(array(non_empty()))),
        (
            "updateDependsOn",
            optional(array(super::making::payload::dependency_gate_on_item())),
        ),
        (
            "paths",
            optional(Node::Array(Box::new(non_empty()), vec![Check::Max(8.0)])),
        ),
        (
            "removeAttachmentIds",
            optional(Node::Array(Box::new(non_empty()), vec![Check::Max(100.0)])),
        ),
        ("pathsFrom", optional(paths_from())),
    ]);
    object(shape)
}

/// `PathsFromSchema`.
fn paths_from() -> Node {
    Node::Union {
        discriminator: "kind".to_owned(),
        options: vec![
            object(vec![(
                "kind",
                super::pipelines::payload::literal("anywhere"),
            )]),
            object(vec![
                ("kind", super::pipelines::payload::literal("directory")),
                ("directory", nullable(string())),
            ]),
        ],
    }
}

/// The payload as zod hands it to the handler, or zod's issues.
pub fn check(
    payload: Option<&Value>,
    packs: &[&'static dyn crate::pack::Pack],
) -> Result<Value, Vec<String>> {
    match parse_payload(&schema(packs), payload) {
        Ok(Ok(parsed)) => Ok(parsed),
        Ok(Err(issues)) => Err(issues),
        Err(Unread) => Err(vec!["Invalid input".to_owned()]),
    }
}

// ── Reading the input ───────────────────────────────────────────────

fn has(input: &Value, key: &str) -> bool {
    input.get(key).is_some()
}

fn list<'a>(input: &'a Value, key: &str) -> &'a [Value] {
    input
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text_of(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "null".to_owned(),
        Some(other) => other.to_string(),
    }
}

/// The `actingDeviceId` zod handed the handler.
fn acting_of(input: &Value) -> Acting {
    match input.get("actingDeviceId") {
        None => Acting::Absent,
        Some(Value::String(device)) => Acting::Device(device.clone()),
        Some(_) => Acting::Operator,
    }
}

/// `{ add, remove, update }` as the payload asks them.
fn dependency_request(input: &Value) -> Value {
    json!({
        "add": list(input, "addDependsOn"),
        "remove": list(input, "removeDependsOn"),
        "update": list(input, "updateDependsOn"),
    })
}

fn refused(problem: impl Into<String>) -> Value {
    json!({ "updated": false, "problem": problem.into() })
}

fn nothing() -> Value {
    json!({ "updated": false, "problem": null })
}

fn get_item(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| crate::core::store::items::get_item(connection, item_id))
}

/// `announceItem(itemId, result)`.
fn announce(store: &Store, item_id: &str, result: Value) -> Value {
    store.push("items:changed", json!({ "itemId": item_id }));
    result
}

// ── Who may edit ────────────────────────────────────────────────────

/// `actingCaller(db, actingDeviceId)`'s person's name, or the operator's.
fn who_asked(store: &Store, acting: &Acting) -> Outcome<String> {
    let caller = store.read(|connection| acting_caller(connection, acting))?;
    Ok(caller
        .person
        .as_ref()
        .and_then(|person| person.get("name"))
        .and_then(Value::as_str)
        .map_or_else(|| "the organisation's operator".to_owned(), str::to_owned))
}

/// `refusedOnGroupStep(db, item, actingDeviceId, "edit") ?? refusedEditOnReplica(db, item)`.
fn not_theirs(store: &Store, item: &Value, acting: &Acting) -> Outcome<Option<String>> {
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    // `actingCaller`: the local person's row must be there (`localPerson`'s throw).
    let caller = store.read(|connection| acting_caller(connection, acting))?;
    let replica = store.is_replica(Some(&item_id));
    // Served, on a step that waits on a group: the organisation server's to judge.
    if caller.served && !replica && waits_on_a_group(store, item)? {
        return Err(super::moves::served_door(CHANNEL));
    }
    if !replica {
        return Ok(None);
    }
    refused_edit_on_replica(store, item)
}

/// `refusedEditOnReplica(db, item)` (EO-368): on a record's copy, an item on a step that waits on
/// a group is edited only by the person here who holds it, confirmed by the record; anything else
/// is refused, and said on the thread as an escalation mentioning the person here.
pub(crate) fn refused_edit_on_replica(store: &Store, item: &Value) -> Outcome<Option<String>> {
    let Some(step) = step_for_item(store, item)? else {
        return Ok(None);
    };
    let Some(group_id) = step
        .get("ownerGroupId")
        .and_then(Value::as_str)
        .filter(|_| step.get("type").and_then(Value::as_str) == Some("user"))
        .map(str::to_owned)
    else {
        return Ok(None);
    };
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    let key = text_of(item, "key");
    let assignee = item
        .get("assigneeId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let (you, group_name, provisional, holder) = store.read(|connection| {
        let you = signed_in_person_id(connection)?;
        let group = first(
            connection,
            "SELECT name FROM groups WHERE groups.id = ?1",
            &[bound(&group_id)],
        )?
        .and_then(|row| match row.into_iter().next() {
            Some(Sql::Text(name)) => Some(name),
            _ => None,
        })
        .unwrap_or_else(|| "its group".to_owned());
        let provisional = first(
            connection,
            "SELECT id FROM record_commands WHERE (record_commands.item_id = ?1 AND record_commands.kind IN ('claim', 'assign', 'takeover'))",
            &[bound(&item_id)],
        )?
        .is_some();
        let holder = match &assignee {
            None => Value::Null,
            Some(id) => {
                let name = first(
                    connection,
                    "SELECT name FROM people WHERE people.id = ?1",
                    &[bound(id)],
                )?
                .and_then(|row| match row.into_iter().next() {
                    Some(Sql::Text(name)) if !name.is_empty() => Some(name),
                    _ => None,
                })
                .unwrap_or_else(|| "someone else".to_owned());
                json!({ "id": id, "name": name })
            }
        };
        Ok((you, group, provisional, holder))
    })?;
    let yours = assignee.as_deref() == Some(you.as_str());
    if yours && !provisional {
        return Ok(None);
    }
    let lines = crate::core::record::gated::record_lines::step_refusal_line;
    let line = if yours {
        crate::core::record::gated::record_lines::edit_awaiting_hold_line(key, group_name)
            .map_err(Thrown)?
    } else {
        let why = if assignee.is_none() {
            "unclaimed"
        } else {
            "heldBy"
        };
        lines(
            key,
            "edit".to_owned(),
            json!({ "why": why, "groupName": group_name, "holder": holder }),
            Value::Null,
        )
        .map_err(Thrown)?
        .as_str()
        .unwrap_or_default()
        .to_owned()
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "kind": "escalation",
            "body": line,
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
            "staysHere": true,
        }),
    )?;
    Ok(Some(line))
}

// ── The criteria ────────────────────────────────────────────────────

/// `CriteriaEdit`.
struct CriteriaEdit {
    names: Vec<String>,
    current_name: String,
    write_name: String,
    before: Vec<String>,
    sent: Option<Vec<String>>,
    sent_in: Vec<String>,
}

/// `criteriaNameOf(shape)`.
fn criteria_name_of(shape: &Value) -> Outcome<String> {
    Ok(
        core_schemas_specshape_rs::port::criteria_field(shape.clone())
            .map_err(Thrown)?
            .and_then(|field| field.get("name").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| "acceptance_criteria".to_owned()),
    )
}

/// `tidyCriteria(sent)`.
fn tidy_criteria(sent: &[Value]) -> Vec<String> {
    sent.iter()
        .filter_map(Value::as_str)
        .map(|line| js_trim(line).to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

/// `shapeOf(db, item)`: the shape of the type the item is, or the empty one.
fn shape_of(store: &Store, item: &Value) -> Outcome<Value> {
    let type_id = item.get("typeId").cloned().unwrap_or(Value::Null);
    store.read(|connection| {
        Ok(
            match first(
                connection,
                "SELECT spec_shape FROM item_types WHERE item_types.id = ?1",
                &[bind(&type_id)],
            )? {
                Some(row) => json_column(&row[0], "item_types.spec_shape")?,
                None => json!({ "fields": [] }),
            },
        )
    })
}

/// `criteriaEditFor(db, item, input, target)`.
fn criteria_edit_for(
    item: &Value,
    current: &Value,
    input: &Value,
    target: Option<&ItemType>,
) -> Outcome<CriteriaEdit> {
    let current_name = criteria_name_of(current)?;
    let target_name = target
        .map(|target| criteria_name_of(&target.spec_shape))
        .transpose()?;
    let mut names = vec![current_name.clone()];
    if let Some(name) = &target_name
        && !names.contains(name)
    {
        names.push(name.clone());
    }
    let spec = input.get("spec");
    let in_spec = |name: &str| spec.and_then(|spec| spec.get(name));
    let mut sent_in = Vec::new();
    if has(input, "acceptanceCriteria") {
        sent_in.push("acceptanceCriteria".to_owned());
    }
    sent_in.extend(names.iter().filter(|name| in_spec(name).is_some()).cloned());
    let from_spec: Vec<Value> = names
        .iter()
        .find_map(|name| in_spec(name))
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter(|entry| entry.is_string())
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let before = core_domain_rs::port::acceptance_criteria_of(item.clone(), current.clone())
        .map_err(Thrown)?
        .as_array()
        .map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let sent = if sent_in.is_empty() {
        None
    } else {
        Some(match input.get("acceptanceCriteria") {
            Some(Value::Array(sent)) => tidy_criteria(sent),
            _ => tidy_criteria(&from_spec),
        })
    };
    Ok(CriteriaEdit {
        names,
        write_name: target_name.unwrap_or_else(|| current_name.clone()),
        current_name,
        before,
        sent,
        sent_in,
    })
}

/// `editsOtherSpecFields(input, edit)`.
fn edits_other_spec_fields(input: &Value, edit: &CriteriaEdit) -> bool {
    input
        .get("spec")
        .and_then(Value::as_object)
        .is_some_and(|spec| spec.keys().any(|name| !edit.names.contains(name)))
}

/// `refuseCriteriaEdit(db, item, input, edit, criteria)`.
fn refuse_criteria_edit(
    store: &Store,
    item: &Value,
    input: &Value,
    edit: &CriteriaEdit,
    criteria: &[String],
) -> Outcome<Option<String>> {
    if criteria.is_empty() {
        return Ok(Some("An empty list is not an edit — acceptance criteria are what EO checks the implementer's claim against. Send the criteria you mean, or leave them out of the call to keep the ones the ticket has.".to_owned()));
    }
    // The issue this call leaves the item mirroring, read off the payload where it names one.
    let (held_key, held_sync) = jira_state_of(item);
    let ends_mirroring = match input.get("jiraKey") {
        None => held_key.map(Value::String).unwrap_or(Value::Null),
        Some(sent) => sent.clone(),
    };
    let sync = match input.get("jiraSync") {
        Some(Value::Bool(sync)) => *sync,
        Some(Value::Null) | None => held_sync,
        Some(other) => crate::ported::js::truthy(other),
    };
    if !ends_mirroring.is_null() && sync {
        let key = text_of(item, "key");
        let mirrored = match &ends_mirroring {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        return Ok(Some(format!(
            "{key} mirrors {mirrored}, whose description is where these criteria live, and EO writes no field back to Jira — \
             an edit here would last only until the next pull replaced it with the issue's own. Change them on {mirrored} and EO reads \
             them back within the minute, or switch this ticket's Jira sync off first if it should stop following that issue."
        )));
    }
    let answers_the_refusal = edit.before.is_empty()
        && !has(input, "title")
        && !has(input, "body")
        && !has(input, "type")
        && !edits_other_spec_fields(input, edit);
    refuse_if_untouchable(
        store,
        item,
        if answers_the_refusal {
            "missing-criteria"
        } else {
            "content"
        },
    )
}

/// `noteCriteriaEdit(db, itemId, before)`.
fn note_criteria_edit(store: &Store, item_id: &str, before: &[String]) -> Outcome<()> {
    let mut body = vec![
        "Acceptance criteria were edited on this ticket.".to_owned(),
        String::new(),
    ];
    if before.is_empty() {
        body.push("EO had none recorded before this.".to_owned());
    } else {
        body.push("**They were:**".to_owned());
        body.push(String::new());
        body.extend(before.iter().map(|line| format!("> - {line}")));
    }
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "kind": "decision",
            "body": body.join("\n"),
        }),
    )?;
    Ok(())
}

// ── The git extension's fields ──────────────────────────────────────

/// `BranchFieldEdit` and `ReviewersEdit`.
enum FieldEdit {
    Absent,
    Unchanged,
    Write(Value),
    Refused(String),
}

/// `GitItemStateSchema`'s fields, in its order, with the values `NO_GIT_STATE` gives them.
const GIT_FIELDS: [(&str, Value); 10] = [
    ("branch", Value::Null),
    ("pullRequest", Value::Null),
    ("baseBranch", Value::Null),
    ("namedBranch", Value::Bool(false)),
    ("attachedAt", Value::Null),
    ("reference", Value::Null),
    ("reviewers", Value::Null),
    ("stackedOn", Value::Null),
    ("restacked", Value::Bool(false)),
    ("pushedHead", Value::Null),
];

/// `readGitState(data)`: the stored state's own fields over `NO_GIT_STATE`, in the schema's order.
fn read_git_state(data: Option<&Value>) -> Map<String, Value> {
    let stored = data.and_then(Value::as_object);
    GIT_FIELDS
        .iter()
        .map(|(name, default)| {
            let value = stored
                .and_then(|stored| stored.get(*name))
                .cloned()
                .unwrap_or_else(|| default.clone());
            ((*name).to_owned(), value)
        })
        .collect()
}

/// `gitStateOf(item)`.
fn git_state_of(item: &Value) -> Map<String, Value> {
    read_git_state(
        item.get("extensions")
            .and_then(|extensions| extensions.get("git")),
    )
}

/// `isDefaultGitState(state)`.
fn is_default_git_state(state: &Map<String, Value>) -> bool {
    GIT_FIELDS.iter().all(|(name, _)| {
        let value = state.get(*name).unwrap_or(&Value::Null);
        if matches!(*name, "namedBranch" | "restacked") {
            !crate::ported::js::truthy(value)
        } else {
            value.is_null()
        }
    })
}

/// The sent text trimmed, a blank one read as clearing.
fn trimmed_or_clear(sent: &Value) -> Value {
    match sent.as_str().map(js_trim) {
        Some(text) if !text.is_empty() => Value::String(text.to_owned()),
        _ => Value::Null,
    }
}

/// `judgeBranchFieldEdit(db, item, sent, field)`.
fn judge_branch_field_edit(
    store: &Store,
    item: &Value,
    sent: Option<&Value>,
    base: bool,
) -> Outcome<FieldEdit> {
    let Some(sent) = sent else {
        return Ok(FieldEdit::Absent);
    };
    let next = trimmed_or_clear(sent);
    let state = git_state_of(item);
    let named = crate::ported::js::truthy(&state["namedBranch"]);
    let current = if base {
        state["baseBranch"].clone()
    } else if named {
        state["branch"].clone()
    } else {
        Value::Null
    };
    if next == current {
        return Ok(FieldEdit::Unchanged);
    }
    let key = text_of(item, "key");
    // `branchInGit(state)`.
    let in_git = match &state["branch"] {
        Value::Null => None,
        _ if named && state["attachedAt"].is_null() => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    };
    if let Some(branch) = in_git {
        let how = if named { "checked out for it" } else { "cut" };
        return Ok(FieldEdit::Refused(if base {
            format!(
                "{key}'s branch `{branch}` has already been {how}, so where it starts is in git history and its base branch can no longer be changed."
            )
        } else {
            format!(
                "{key}'s branch `{branch}` has already been {how}, so the branch it works on can no longer be changed."
            )
        }));
    }
    let item_id = item["id"].as_str().unwrap_or_default();
    if runs::active_run_for_item(store, item_id)?.is_some() {
        return Ok(FieldEdit::Refused(format!(
            "{key} is being worked on right now, and its branch may be being cut as you ask. Try again once the run has finished."
        )));
    }
    if let Value::String(name) = &next {
        if let Some(problem) = crate::core::jobs::branch::branch_name_problem(name) {
            return Ok(FieldEdit::Refused(problem));
        }
        if !works_on_a_branch(store, item)? {
            return Ok(FieldEdit::Refused(if base {
                format!(
                    "{key} does not work on a branch of a git repository where it is, so there is no branch for a base to start."
                )
            } else {
                format!(
                    "{key} does not work on a branch of a git repository where it is, so there is no branch for it to work on."
                )
            }));
        }
    }
    Ok(FieldEdit::Write(next))
}

/// `worksOnABranch(db, item)`: a git workspace, in "Works on a branch" mode, where it stands.
fn works_on_a_branch(store: &Store, item: &Value) -> Outcome<bool> {
    let subject = crate::core::jobs::branch::Subject {
        container: item.get("container") == Some(&Value::Bool(true)),
        workspace_id: item.get("workspaceId").and_then(Value::as_str),
        project_id: item.get("projectId").and_then(Value::as_str),
        step_id: item
            .get("stepId")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    };
    store.read(|connection| crate::core::jobs::branch::works_on_a_branch(connection, &subject))
}

/// `judgeReferenceEdit(item, sent)`.
fn judge_reference_edit(item: &Value, sent: Option<&Value>) -> FieldEdit {
    let Some(sent) = sent else {
        return FieldEdit::Absent;
    };
    let next = trimmed_or_clear(sent);
    if next == git_state_of(item)["reference"] {
        return FieldEdit::Unchanged;
    }
    match next.as_str().and_then(reference_problem) {
        Some(problem) => FieldEdit::Refused(problem),
        None => FieldEdit::Write(next),
    }
}

/// `judgeReviewersEdit(item, sent)`.
fn judge_reviewers_edit(item: &Value, sent: Option<&Value>) -> Outcome<FieldEdit> {
    let Some(sent) = sent else {
        return Ok(FieldEdit::Absent);
    };
    let next = if sent.is_null() {
        Value::Null
    } else {
        let normalised =
            core_schemas_workspaces_rs::port::normalise_reviewers(sent.clone()).map_err(Thrown)?;
        if normalised.get("ok") != Some(&Value::Bool(true)) {
            return Ok(FieldEdit::Refused(text_of(&normalised, "problem")));
        }
        normalised.get("reviewers").cloned().unwrap_or(Value::Null)
    };
    let current = git_state_of(item)["reviewers"].clone();
    Ok(if next == current {
        FieldEdit::Unchanged
    } else {
        FieldEdit::Write(next)
    })
}

// ── `updateItemText` ────────────────────────────────────────────────

/// What a pack's half of the edit came to.
enum PackHalf {
    Refused(String),
    Written {
        notes: Vec<String>,
        kicks: Vec<&'static str>,
    },
    /// A field the pack could not read: the backend's to word.
    Declined,
}

/// `applyJiraEdit(db, item, input)` as the installed packs make it: each pack whose fields the
/// call names writes its half.
fn apply_pack_fields(editing: &Editing, input: &Value, item_id: &str) -> Outcome<PackHalf> {
    let Some(fields) = input.as_object() else {
        return Ok(PackHalf::Written {
            notes: Vec::new(),
            kicks: Vec::new(),
        });
    };
    let now = editing.store.now();
    let mut notes = Vec::new();
    let mut kicks = Vec::new();
    for pack in &editing.packs {
        if !fields
            .keys()
            .any(|key| pack.item_update_fields().contains(&key.as_str()))
        {
            continue;
        }
        let Some(write) = pack.item_update(fields) else {
            return Ok(PackHalf::Declined);
        };
        match editing
            .store
            .write(|transaction| write(transaction, item_id, now))?
        {
            crate::pack::ItemEdited::Refused(problem) => return Ok(PackHalf::Refused(problem)),
            crate::pack::ItemEdited::Written { notes: said, kick } => {
                notes.extend(said);
                kicks.extend(kick);
            }
        }
    }
    Ok(PackHalf::Written { notes, kicks })
}

/// Whether the call names any installed pack's field.
fn asks_packs(editing: &Editing, input: &Value) -> bool {
    input.as_object().is_some_and(|fields| {
        editing.packs.iter().any(|pack| {
            pack.item_update_fields()
                .iter()
                .any(|field| fields.contains_key(*field))
        })
    })
}

/// `updateItemText(db, input)`: the envelope's data, or the call handed back.
fn update_item_text(editing: &Editing, input: &Value) -> Outcome<Option<Value>> {
    let store = editing.store.as_ref();
    let item_id = text_of(input, "itemId");
    let Some(item) = get_item(store, &item_id)? else {
        return Ok(Some(refused(NO_ITEM)));
    };
    let acting = acting_of(input);
    if let Some(problem) = not_theirs(store, &item, &acting)? {
        return Ok(Some(refused(problem)));
    }

    // The type first, before every other refusal.
    let target = match input.get("type").and_then(Value::as_str) {
        None => None,
        Some(slug) => {
            let project = item.get("projectId").cloned().unwrap_or(Value::Null);
            match resolve_item_type(store, &project, slug, None)? {
                Ok(found) => Some(found),
                Err(problem) => return Ok(Some(refused(problem))),
            }
        }
    };

    let current_shape = shape_of(store, &item)?;
    let edit = criteria_edit_for(&item, &current_shape, input, target.as_ref())?;
    if let Some(criteria) = &edit.sent {
        if edit.sent_in.len() > 1 {
            let named: Vec<String> = edit
                .sent_in
                .iter()
                .map(|name| format!("`{name}`"))
                .collect();
            return Ok(Some(refused(format!(
                "This call sends acceptance criteria more than once — as {} — and they are one field. Send it once.",
                named.join(" and ")
            ))));
        }
        if let Some(problem) = refuse_criteria_edit(store, &item, input, &edit, criteria)? {
            return Ok(Some(refused(problem)));
        }
    }
    if edits_other_spec_fields(input, &edit)
        && let Some(problem) = refuse_if_untouchable(store, &item, "content")?
    {
        return Ok(Some(refused(problem)));
    }

    let base_edit = judge_branch_field_edit(store, &item, input.get("baseBranch"), true)?;
    if let FieldEdit::Refused(problem) = base_edit {
        return Ok(Some(refused(problem)));
    }
    let existing_edit = judge_branch_field_edit(store, &item, input.get("existingBranch"), false)?;
    if let FieldEdit::Refused(problem) = existing_edit {
        return Ok(Some(refused(problem)));
    }
    let reference_edit = judge_reference_edit(&item, input.get("reference"));
    if let FieldEdit::Refused(problem) = reference_edit {
        return Ok(Some(refused(problem)));
    }
    let reviewers_edit = judge_reviewers_edit(&item, input.get("reviewers"))?;
    if let FieldEdit::Refused(problem) = reviewers_edit {
        return Ok(Some(refused(problem)));
    }

    // What it waits for, judged whole before the first write.
    let request = dependency_request(input);
    if asks_for_dependency_change(&request) && store.is_replica(Some(&item_id)) {
        return Ok(Some(refused(dependencies_on_the_record_line(&text_of(
            &item, "key",
        )))));
    }
    let dependencies = judge_dependency_change(store, &item, &request)?;
    if dependencies.get("ok") != Some(&Value::Bool(true)) {
        return Ok(Some(refused(text_of(&dependencies, "reason"))));
    }
    let plan = dependencies.get("plan").cloned().unwrap_or(Value::Null);
    let plans_dependencies = ["add", "remove", "update"]
        .iter()
        .any(|key| !list(&plan, key).is_empty());

    // The packs' halves, the other edit that can be refused, and that writes before the spec is
    // judged (as `applyJiraEdit` does).
    let asked_for_packs = asks_packs(editing, input);
    let mut kicks = Vec::new();
    if asked_for_packs {
        match apply_pack_fields(editing, input, &item_id)? {
            PackHalf::Declined => return Ok(None),
            PackHalf::Refused(problem) => return Ok(Some(refused(problem))),
            PackHalf::Written { notes, kicks: said } => {
                for note in notes {
                    comments::post_comment(
                        store,
                        &json!({
                            "itemId": item_id,
                            "author": { "type": "engine" },
                            "kind": "note",
                            "body": note,
                        }),
                    )?;
                }
                kicks = said;
            }
        }
    }

    // The patch: the text, the type, the git fields.
    let mut columns: Vec<(&str, Sql)> = Vec::new();
    if let Some(title) = input.get("title") {
        columns.push(("title", bind(title)));
    }
    if let Some(body) = input.get("body") {
        columns.push(("body", bind(body)));
    }
    if let Some(priority) = input.get("priority") {
        columns.push(("priority", bind(priority)));
    }
    let mut git: Vec<(&str, Value)> = Vec::new();
    if let FieldEdit::Write(value) = &base_edit {
        git.push(("baseBranch", value.clone()));
    }
    if let FieldEdit::Write(value) = &existing_edit {
        git.push(("branch", value.clone()));
        git.push(("namedBranch", Value::Bool(!value.is_null())));
        git.push(("attachedAt", Value::Null));
    }
    if let FieldEdit::Write(value) = &reference_edit {
        git.push(("reference", value.clone()));
    }
    if let FieldEdit::Write(value) = &reviewers_edit {
        git.push(("reviewers", value.clone()));
    }

    // The spec, written once from the criteria and the type's other fields.
    let criteria = edit.sent.clone();
    let moves_fields = edit.write_name != edit.current_name;
    let list_changed = criteria
        .as_ref()
        .is_some_and(|criteria| criteria.join("\n") != edit.before.join("\n"));
    let writes_criteria = criteria.is_some() && (list_changed || moves_fields);
    let other_fields: Vec<(String, Value)> = input
        .get("spec")
        .and_then(Value::as_object)
        .map(|spec| {
            spec.iter()
                .filter(|(name, _)| !edit.names.contains(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    let edits_spec = writes_criteria || !other_fields.is_empty();
    let mut merged = item
        .get("spec")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (name, value) in other_fields {
        merged.insert(name, value);
    }
    if writes_criteria && let Some(criteria) = &criteria {
        merged.insert(edit.write_name.clone(), json!(criteria));
    }
    if writes_criteria && moves_fields {
        merged.shift_remove(&edit.current_name);
    }
    let merged = Value::Object(merged);

    // What the item will hold, held to the shape it will have.
    let edited_type = match &target {
        Some(target) => Some((target.slug.clone(), target.spec_shape.clone())),
        None => {
            let type_id = item.get("typeId").cloned().unwrap_or(Value::Null);
            store.read(|connection| {
                first(
                    connection,
                    "SELECT slug, spec_shape FROM item_types WHERE item_types.id = ?1",
                    &[bind(&type_id)],
                )?
                .map(|row| {
                    Ok((
                        crate::core::store::sql::text(&row[0]).unwrap_or_default(),
                        json_column(&row[1], "item_types.spec_shape")?,
                    ))
                })
                .transpose()
            })?
        }
    };
    if (edits_spec || target.is_some())
        && let Some((slug, shape)) = &edited_type
    {
        let issues = spec_issues(shape, Some(&merged))?;
        if !issues.is_empty() {
            let missing = missing_spec_fields(shape, &issues)?;
            let problem = if missing.is_empty() {
                format!(
                    "A {slug} does not accept this:\n{}",
                    format_issues(&issues)?
                )
            } else {
                let phrases: Vec<String> = missing
                    .iter()
                    .map(|field| text_of(field, "phrase"))
                    .collect();
                format!("A {slug} needs {}.", phrases.join(", "))
            };
            return Ok(Some(refused(problem)));
        }
    }
    if edits_spec {
        columns.push(("spec", json_text(&merged)));
    }
    if let Some(target) = &target {
        columns.push(("type_id", bind(&target.id)));
    }

    let named_nothing = columns.is_empty()
        && git.is_empty()
        && !asked_for_packs
        && criteria.is_none()
        && matches!(base_edit, FieldEdit::Absent)
        && matches!(existing_edit, FieldEdit::Absent)
        && matches!(reference_edit, FieldEdit::Absent)
        && matches!(reviewers_edit, FieldEdit::Absent)
        && !plans_dependencies;
    if named_nothing {
        return Ok(Some(nothing()));
    }

    if !columns.is_empty() || !git.is_empty() {
        update_item(store, &item_id, &columns, &git)?;
    }
    if list_changed {
        note_criteria_edit(store, &item_id, &edit.before)?;
    }
    // The packs' loops the edit left something for (`requestJiraPullDrain`).
    if let Some(kicker) = store.writer().kicker() {
        for kick in kicks {
            kicker(kick);
        }
    }
    let applied = if plans_dependencies {
        let by = who_asked(store, &acting)?;
        let header = dependency_change_header(&text_of(&item, "key"), &by, None);
        let packs = editing.packs.clone();
        let warn = |item: &Value, dependency: &Value, step_id: &str| -> Outcome<Option<String>> {
            for pack in &packs {
                if let Some(warning) =
                    pack.reached_gate_warning(store, item, dependency, step_id)?
                {
                    return Ok(Some(warning));
                }
            }
            Ok(None)
        };
        Some(apply_dependency_change(store, &warn, &plan, &header)?)
    } else {
        None
    };
    let mut answer = json!({ "updated": true, "problem": null });
    if let Some(applied) = applied {
        answer["dependencies"] = summarise_dependency_change(&applied);
    }
    Ok(Some(announce(store, &item_id, answer)))
}

/// `updateItem(db, id, patch)`: the columns and `updated_at`, then the `git` extension merged over
/// what it holds, its row gone where nothing git-shaped is left.
fn update_item(
    store: &Store,
    item_id: &str,
    columns: &[(&str, Sql)],
    git: &[(&str, Value)],
) -> Outcome<()> {
    let now = store.now();
    store.write(|transaction| {
        let mut statement = "UPDATE items SET updated_at = ?1".to_owned();
        let mut parameters = vec![Sql::Integer(now)];
        for (column, value) in columns {
            parameters.push(value.clone());
            statement.push_str(&format!(", {column} = ?{}", parameters.len()));
        }
        parameters.push(bound(item_id));
        statement.push_str(&format!(" WHERE items.id = ?{}", parameters.len()));
        transaction.execute(&statement, rusqlite::params_from_iter(parameters))?;
        if git.is_empty() {
            return Ok(());
        }
        let stored = first(
            transaction,
            "SELECT data FROM item_extensions WHERE (item_extensions.item_id = ?1 AND item_extensions.extension = 'git')",
            &[bound(item_id)],
        )?
        .map(|row| json_column(&row[0], "item_extensions.data"))
        .transpose()?;
        let mut state = read_git_state(stored.as_ref());
        for (name, value) in git {
            state.insert((*name).to_owned(), value.clone());
        }
        if is_default_git_state(&state) {
            transaction.execute(
                "DELETE FROM item_extensions WHERE (item_extensions.item_id = ?1 AND item_extensions.extension = 'git')",
                [item_id],
            )?;
        } else {
            transaction.execute(
                "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, 'git', ?2, ?3) \
                 ON CONFLICT (item_id, extension) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
                rusqlite::params_from_iter([
                    bound(item_id),
                    json_text(&Value::Object(state)),
                    Sql::Integer(now),
                ]),
            )?;
        }
        Ok(())
    })
}

// ── `updateItemFields` ──────────────────────────────────────────────

/// `dependenciesOnTheRecordLine(itemKey)`.
fn dependencies_on_the_record_line(item_key: &str) -> String {
    format!(
        "{item_key} is on a project your organisation's record holds, and what it waits for is changed there, apart from anything else about it."
    )
}

/// `updateItemFields(db, record, input)`: a record-held item's edges asked of the record, alone;
/// everything else `updateItemText`.
async fn update_item_fields(editing: &Editing, input: &Value) -> Outcome<Option<Value>> {
    let store = editing.store.as_ref();
    let item_id = text_of(input, "itemId");
    let request = dependency_request(input);
    if !asks_for_dependency_change(&request) || !store.is_replica(Some(&item_id)) {
        return update_item_text(editing, input);
    }
    let Some(item) = get_item(store, &item_id)? else {
        return Ok(Some(refused(NO_ITEM)));
    };
    let others: Vec<String> = input
        .as_object()
        .map(|fields| {
            fields
                .iter()
                .filter(|(name, _)| {
                    ![
                        "itemId",
                        "actingDeviceId",
                        "addDependsOn",
                        "removeDependsOn",
                        "updateDependsOn",
                        "pathsFrom",
                    ]
                    .contains(&name.as_str())
                })
                .filter(|(name, value)| {
                    !(["paths", "removeAttachmentIds", "updateDependsOn"].contains(&name.as_str())
                        && value.as_array().is_some_and(Vec::is_empty))
                })
                .map(|(name, _)| format!("`{name}`"))
                .collect()
        })
        .unwrap_or_default();
    if !others.is_empty() {
        return Ok(Some(refused(format!(
            "{} Send addDependsOn, removeDependsOn and updateDependsOn in a call of their own, and {} in another.",
            dependencies_on_the_record_line(&text_of(&item, "key")),
            others.join(", ")
        ))));
    }
    let acting = acting_of(input);
    if let Some(problem) = not_theirs(store, &item, &acting)? {
        return Ok(Some(refused(problem)));
    }
    let by = who_asked(store, &acting)?;
    let answer = editing
        .record
        .change_dependencies(json!({
            "itemId": item_id,
            "add": request["add"],
            "remove": request["remove"],
            "update": request["update"],
            "by": by,
        }))
        .await?;
    if answer.get("ok") != Some(&Value::Bool(true)) {
        return Ok(Some(refused(text_of(&answer, "problem"))));
    }
    let dependencies = answer.get("dependencies").cloned().unwrap_or(Value::Null);
    if dependencies.is_null() {
        return Ok(Some(nothing()));
    }
    Ok(Some(announce(
        store,
        &item_id,
        json!({ "updated": true, "problem": null, "dependencies": dependencies }),
    )))
}

// ── `updateItemCommand` ─────────────────────────────────────────────

/// `removalRefusal(db, itemId, itemKey, attachmentId)`.
fn removal_refusal(
    store: &Store,
    item_id: &str,
    item_key: &str,
    attachment_id: &str,
) -> Outcome<Option<String>> {
    let existing = store.read(|connection| {
        crate::core::repo::attachments::get_attachment(connection, attachment_id)
    })?;
    let Some(existing) = existing.filter(|existing| existing["itemId"] == json!(item_id)) else {
        return Ok(Some(format!(
            "There is no file {attachment_id} on {item_key}."
        )));
    };
    if !existing["commentId"].is_null() {
        return Ok(Some(format!(
            "{} ({attachment_id}) is on a comment, and goes only with that comment.",
            text_of(&existing, "name")
        )));
    }
    Ok(None)
}

/// What the files path's transaction leaves: the edited item and the attachments it stored, or the
/// answer that stopped it (`None` where the edit is handed back).
type Written = Result<(Value, Vec<Value>), Option<Value>>;

/// `updateItemCommand(db, record, input, storage)`: the edit, with item files added by path and
/// removed by id in the same transaction (EO-704).
pub async fn update(editing: &Editing, input: Value) -> Outcome<Option<Value>> {
    let store = editing.store.as_ref();
    let paths: Vec<String> = list(&input, "paths")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut removals: Vec<String> = Vec::new();
    for id in list(&input, "removeAttachmentIds")
        .iter()
        .filter_map(Value::as_str)
    {
        if !removals.iter().any(|seen| seen == id) {
            removals.push(id.to_owned());
        }
    }
    let item_id = text_of(&input, "itemId");
    let record_makes_it =
        asks_for_dependency_change(&dependency_request(&input)) && store.is_replica(Some(&item_id));
    if (paths.is_empty() && removals.is_empty()) || record_makes_it {
        return update_item_fields(editing, &input).await;
    }

    let Some(item) = get_item(store, &item_id)? else {
        return Ok(Some(refused(NO_ITEM)));
    };
    let item_key = text_of(&item, "key");
    if let Some(problem) = not_theirs(store, &item, &acting_of(&input))? {
        return Ok(Some(refused(problem)));
    }
    let Some(files) = editing.files.clone() else {
        return Ok(Some(refused(
            "This installation has nowhere to keep a file.",
        )));
    };

    let mut problems = Vec::new();
    for id in &removals {
        if let Some(problem) = removal_refusal(store, &item_id, &item_key, id)? {
            problems.push(problem);
        }
    }
    let grant: Option<PathsFrom> = paths_from_of(&input);
    let lists = [paths.clone()];
    let granted = if paths.is_empty() {
        None
    } else {
        match check_item_uploads(grant.as_ref(), &lists, Some(&files)) {
            Ok((from, _)) => Some(from.clone()),
            Err(problem) => {
                problems.push(problem);
                None
            }
        }
    };
    if !problems.is_empty() {
        return Ok(Some(refused(problems.join(" "))));
    }
    let stored: Vec<Value> = match &granted {
        None => Vec::new(),
        Some(from) => match store_item_uploads(store, &files, from, &lists) {
            Ok(records) => records.into_iter().flatten().collect(),
            Err(problem) => return Ok(Some(refused(problem))),
        },
    };

    // The text, the new files and the removals, in one transaction.
    let mut text = input.clone();
    if let Some(fields) = text.as_object_mut() {
        for key in ["paths", "removeAttachmentIds", "pathsFrom"] {
            fields.shift_remove(key);
        }
    }
    let ours = !store.is_replica(Some(&item_id));
    store.begin()?;
    let written = (|| -> Outcome<Written> {
        let edited = match update_item_text(editing, &text)? {
            None => return Ok(Err(None)),
            Some(edited) => edited,
        };
        if !edited["problem"].is_null() {
            return Ok(Err(Some(edited)));
        }
        // `addItemAttachments` with nothing to add writes and announces nothing.
        if !stored.is_empty() {
            add_item_attachments(store, ours, &item_id, &stored)?;
        }
        let mut removed = Vec::new();
        let now = store.now();
        let new_id = || store.new_id();
        for id in &removals {
            let gone = store.write(|transaction| {
                let Some(record) = crate::core::repo::attachments::get_attachment(transaction, id)?
                else {
                    return Ok(None);
                };
                if !record["commentId"].is_null() || record["itemId"] != json!(item_id) {
                    return Ok(None);
                }
                crate::core::repo::attachments::remove_item_file(
                    transaction,
                    &record,
                    ours,
                    &new_id,
                    now,
                )?;
                Ok(Some(record))
            })?;
            if let Some(gone) = gone {
                store.fire([Fired::ItemAttachmentRemoved {
                    attachment: gone.clone(),
                }]);
                removed.push(gone);
            }
        }
        Ok(Ok((edited, removed)))
    })();
    let (edited, removed) = match written {
        Ok(Ok(done)) => {
            store.end(true)?;
            done
        }
        Ok(Err(refusal)) => {
            store.end(false)?;
            files.rollback(&stored);
            return Ok(refusal);
        }
        Err(error) => {
            let _ = store.end(false);
            files.rollback(&stored);
            return Err(error);
        }
    };
    for gone in &removed {
        remove_managed(gone);
    }
    store.push("items:changed", json!({ "itemId": item_id }));
    let mut answer = edited;
    answer["updated"] = Value::Bool(true);
    Ok(Some(answer))
}

/// The channel's envelope for `payload`, or the payload handed back.
pub fn answer_later(editing: Editing, payload: Option<&Value>) -> LocalFuture<Answered> {
    let input = match check(payload, &editing.packs) {
        Ok(input) => input,
        Err(issues) => {
            return Box::pin(std::future::ready(Answered::Envelope(
                crate::ported::refused(CHANNEL, issues),
            )));
        }
    };
    Box::pin(async move {
        Answered::Envelope(match update(&editing, input).await {
            Ok(Some(data)) => crate::ported::ok(data),
            Ok(None) => return Answered::HandBack,
            Err(Thrown(error)) => {
                eprintln!("[eo-core] {CHANNEL} could not be answered: {error}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        })
    })
}

/// Where no Node backend is spawned, `items:update` answered on the core's actor
/// (`core.channels.answer`), never handed back where nothing could take it (rust/W8.md LF-2).
pub fn register_without_backend(
    router: crate::router::Router,
    owns: &crate::core::owns::RustOwns,
    core: &crate::core::actor::CoreHandle,
) -> crate::router::Router {
    if !owns.has(super::OWNER) {
        return router;
    }
    let core = core.clone();
    router.with(
        CHANNEL,
        move |request: crate::router::Request| -> crate::router::Answer {
            let mut args = Map::new();
            args.insert("channel".into(), Value::String(request.channel.clone()));
            if let Some(payload) = request.payload {
                args.insert("payload".into(), payload);
            }
            let answer = core.call(&format!("core.{}.answer", super::NAME), Value::Object(args));
            Box::pin(async move {
                match answer.await {
                    Ok(answer) => answer,
                    Err(error) => {
                        eprintln!("[eo-core] {CHANNEL} could not be answered: {error}");
                        json!({ "ok": false, "error": { "message": "Internal error" } })
                    }
                }
            })
        },
    )
}
