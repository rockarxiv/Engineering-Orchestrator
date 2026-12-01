//! A proposal card approved in a conversation (`roles/discussion.ts`, EO-188, EO-190, EO-600,
//! EO-735, KAN-147, KAN-164): which of its run's proposals a card is (`proposalOfComment`), the
//! proposal applied whole or not at all (`applyDiscussionProposal`, `applyOne`), an amendment and a
//! reorder (`applyAmendment`, `applyReorder`, `reorderOnTheRecord`), a single-item proposal as a
//! hand-over (`handedOver`), and the fields a project added that a person may set before pressing
//! Create (`addedFieldsOf`, `addedValuesFor`).
//!
//! The proposal is read again from the run behind the card, through `DiscussionOutputSchema`, so
//! what is built is what was displayed. Every refusal is a sentence the caller says in the thread
//! (invariant 8); nothing here moves an item (invariant 1). An amendment says on the amended item
//! what changed and why, since that item's thread is all its next agent reads (invariant 4).
//!
//! `applyDiscussionProposal` opens a transaction of its own and throws a refusal through it so it
//! rolls back; that transaction is asked through [`Deps::transaction`], as `applyModuleChange`'s
//! is, and W7d runs what it holds in one. Every refusal the doors it calls can make is judged
//! before they write (`discussion_apply.rs`), so the rollback has nothing of theirs to take back.

use std::cell::RefCell;

use serde_json::{Map, Value, json};

use crate::core::store::sql::{bind, json_text};
use crate::core::store::{Outcome, Store, Thrown, comments};
use crate::core::unported::Deps;

use super::conversation_thread::{ConversationThread, Schema, output_of, run_of, thread_of};
use super::dependency_change::{ReachedGateWarning, change_item_dependencies};
use super::discussion_apply::{apply_new_feature, apply_new_item, named_reference, refusal};
use super::guards::refuse_if_untouchable;
use super::item_create::{get_item_by_key, resolve_type};
use super::prompts::ASSIST_ACTION;
use super::proposal::PROPOSAL_KIND;
use super::reads::get_item;
use super::refine_apply::type_of;
use super::{field, number, template, text, thrown};

/// `DiscussionOutputSchema`: `message`, `questions` and `proposals`, with what they default to,
/// and nothing else kept. Read through the proposal and question schemas `AssistOutputSchema`
/// composes (EO-188) — with the rest of an assistant's answer left out, its refinements are
/// `DiscussionOutputSchema`'s one: a turn asks or proposes.
pub const DISCUSSION_OUTPUT: Schema = Schema {
    name: "DiscussionOutputSchema",
    parse: discussion_output,
};

fn discussion_output(value: &Value) -> Option<Value> {
    let Value::Object(fields) = value else {
        return None;
    };
    let mut kept = Map::new();
    for key in ["message", "questions", "proposals"] {
        if let Some(given) = fields.get(key) {
            kept.insert(key.into(), given.clone());
        }
    }
    let parsed =
        core_schemas_assist_rs::port::assist_output_safe_parse(Value::Object(kept)).ok()?;
    if parsed.get("success") != Some(&Value::Bool(true)) {
        return None;
    }
    let data = parsed.get("data")?;
    Some(json!({
        "message": data.get("message").cloned().unwrap_or(Value::Null),
        "questions": data.get("questions").cloned().unwrap_or_else(|| json!([])),
        "proposals": data.get("proposals").cloned().unwrap_or_else(|| json!([])),
    }))
}

/// `workProjectId(db, conversation)` through `chatPipelineProjectId`: the conversation's project,
/// or for a chat opened before any project existed the oldest (`listProjects(db)[0]`).
pub fn work_project_id(store: &Store, conversation: &Value) -> Outcome<Value> {
    match field(conversation, "projectId") {
        Some(project) if !project.is_null() => Ok(project.clone()),
        _ => store.read(|connection| {
            Ok(crate::core::store::sql::first(
                connection,
                "SELECT id FROM projects ORDER BY projects.created_at ASC",
                &[],
            )?
            .map_or(Value::Null, |row| crate::core::store::sql::js(&row[0])))
        }),
    }
}

/// `isWorkProposal(db, comment, thread?)`: a proposal card on an `assist` run.
fn is_work_proposal(
    store: &Store,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<bool> {
    if text(comment, "kind") != Some(PROPOSAL_KIND) {
        return Ok(false);
    }
    let Some(run_id) = text(comment, "runId") else {
        return Ok(false);
    };
    Ok(run_of(store, Some(run_id), thread)?
        .is_some_and(|run| text(&run, "action") == Some(ASSIST_ACTION)))
}

/// `proposalOfComment(db, conversation, proposalCommentId, thread?)`: which of its run's
/// proposals a card is, counting the rejections a refused proposal was posted as.
pub fn proposal_of_comment(
    store: &Store,
    conversation: &Value,
    comment_id: &str,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    let owned;
    let here = match thread {
        Some(thread) => thread,
        None => {
            owned = thread_of(store, text(conversation, "id").unwrap_or_default(), None)?;
            &owned
        }
    };
    let Some(comment) = here.find(comment_id) else {
        return Ok(None);
    };
    if !is_work_proposal(store, comment, Some(here))? {
        return Ok(None);
    }
    let run_id = text(comment, "runId");
    let Some(output) = here.output(run_id, DISCUSSION_OUTPUT)? else {
        return Ok(None);
    };
    let position = here
        .agent_comments_of(run_id)
        .into_iter()
        .filter(|entry| matches!(text(entry, "kind"), Some(kind) if kind == PROPOSAL_KIND || kind == "rejection"))
        .position(|entry| text(entry, "id") == text(comment, "id"));
    Ok(position.and_then(|index| {
        field(&output, "proposals")
            .and_then(|proposals| proposals.get(index))
            .cloned()
    }))
}

/// What a refusal thrown through the transaction carries out, so it is told from a fault.
const REFUSED: &str = "Refused";

/// `applyDiscussionProposal(db, conversation, proposalCommentId, pipelineId, chosenType,
/// addedValues)`: the proposal a person approved, built whole in one transaction, or why not.
pub fn apply_discussion_proposal(
    deps: Deps<'_>,
    warn: ReachedGateWarning<'_>,
    conversation: &Value,
    comment_id: &str,
    pipeline_id: Option<&str>,
    chosen_type: Option<&Value>,
    added_values: &[Value],
) -> Outcome<Value> {
    let store = deps.store;
    let listed =
        comments::list_comments_for_item(store, text(conversation, "id").unwrap_or_default())?;
    let Some(comment) = listed
        .iter()
        .find(|entry| text(entry, "id") == Some(comment_id))
    else {
        return Ok(refusal(
            "That is not a proposal, so there is nothing to apply.",
        ));
    };
    if !is_work_proposal(store, comment, None)? {
        return Ok(refusal(
            "That is not a proposal, so there is nothing to apply.",
        ));
    }
    if output_of(store, text(comment, "runId"), DISCUSSION_OUTPUT, None)?.is_none() {
        return Ok(refusal(
            "The run behind this proposal no longer has a readable result, so there is nothing to build from it.",
        ));
    }
    let Some(proposal) = proposal_of_comment(store, conversation, comment_id, None)? else {
        return Ok(refusal(
            "That proposal is no longer readable on the run that produced it.",
        ));
    };

    // A refusal throws to roll the transaction back, and is answered as the refusal it was.
    let refused: RefCell<Option<Value>> = RefCell::new(None);
    let done = deps.transaction(|| {
        let result = apply_one(
            store,
            warn,
            conversation,
            &proposal,
            pipeline_id,
            chosen_type,
            added_values,
        )?;
        if field(&result, "ok") == Some(&Value::Bool(true)) {
            return Ok(result);
        }
        *refused.borrow_mut() = Some(field(&result, "reason").cloned().unwrap_or(Value::Null));
        Err(Thrown(REFUSED.to_owned()))
    });
    match done {
        Ok(result) => Ok(result),
        Err(error) => match refused.take() {
            Some(reason) => Ok(json!({ "ok": false, "reason": reason })),
            None => Err(error),
        },
    }
}

/// `Object.entries(values)`'s order: the keys that are array indices first, ascending, then the
/// rest as written.
pub(crate) fn js_entries(values: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |key: &str| -> Option<u32> {
        let canonical = !key.is_empty()
            && key.bytes().all(|byte| byte.is_ascii_digit())
            && (key == "0" || !key.starts_with('0'));
        if canonical {
            key.parse::<u32>().ok().filter(|index| *index < u32::MAX)
        } else {
            None
        }
    };
    let mut indexed: Vec<(u32, (&String, &Value))> = values
        .iter()
        .filter_map(|entry| index(entry.0).map(|at| (at, entry)))
        .collect();
    indexed.sort_by_key(|(at, _)| *at);
    let mut entries: Vec<(&String, &Value)> = indexed.into_iter().map(|(_, entry)| entry).collect();
    entries.extend(values.iter().filter(|(key, _)| index(key).is_none()));
    entries
}

/// `addedFieldsOf(db, projectId, name)`: the fields this project added to the type a name
/// resolves to here (EO-735), in the type's order, as `{ name, label, kind }`.
pub fn added_fields_of(store: &Store, project_id: &Value, name: &Value) -> Outcome<Vec<Value>> {
    let Ok(found) = resolve_type(store, project_id, name)? else {
        return Ok(Vec::new());
    };
    Ok(
        core_schemas_specshape_rs::port::spec_fields(found.spec_shape)
            .map_err(thrown)?
            .into_iter()
            .filter(|spec_field| {
                crate::ported::js::truthy(field(spec_field, "added").unwrap_or(&Value::Null))
            })
            .map(|spec_field| {
                json!({
                    "name": field(&spec_field, "name").cloned().unwrap_or(Value::Null),
                    "label": field(&spec_field, "label").cloned().unwrap_or(Value::Null),
                    "kind": field(&spec_field, "kind").cloned().unwrap_or(Value::Null),
                })
            })
            .collect(),
    )
}

/// `addedValuesFor(db, projectId, type, title, values)`: one row's values as what it files would
/// carry them — unset ones dropped — or why one may not be set this way.
fn added_values_for(
    store: &Store,
    project_id: &Value,
    item_type: &Value,
    title: &str,
    values: &Value,
) -> Outcome<Result<Map<String, Value>, String>> {
    let allowed: Vec<Value> = added_fields_of(store, project_id, item_type)?
        .into_iter()
        .filter_map(|added| field(&added, "name").cloned())
        .collect();
    let mut set = Map::new();
    let empty = Map::new();
    for (name, value) in js_entries(values.as_object().unwrap_or(&empty)) {
        if !allowed
            .iter()
            .any(|allowed| allowed.as_str() == Some(name.as_str()))
        {
            return Ok(Err(format!(
                "“{name}” is not a field this project added to the type of \"{title}\", so it cannot be set before creating it."
            )));
        }
        if !value.is_null() {
            set.insert(name.clone(), value.clone());
        }
    }
    Ok(Ok(set))
}

/// `{ ...base, ...more }` for two objects.
fn spread(base: Option<&Value>, more: Map<String, Value>) -> Value {
    let mut out = base.and_then(Value::as_object).cloned().unwrap_or_default();
    for (key, value) in more {
        out.insert(key, value);
    }
    Value::Object(out)
}

/// The row a value names (`stories[row]`), where it is a whole, non-negative index.
fn row_index(row: Option<&Value>) -> Option<usize> {
    let row = row?.as_f64()?;
    (row >= 0.0 && row.fract() == 0.0 && row < 9_007_199_254_740_992.0)
        .then(|| format!("{row:.0}").parse().ok())
        .flatten()
}

/// `This proposal has no item ${row + 1} to set fields on.`
fn no_such_row(row: Option<&Value>) -> Value {
    let row = row.and_then(Value::as_f64).unwrap_or(f64::NAN);
    refusal(format!(
        "This proposal has no item {} to set fields on.",
        number(row + 1.0)
    ))
}

/// `applyOne(db, conversation, proposal, pipelineId, chosenType, addedValues)`.
fn apply_one(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    conversation: &Value,
    proposal: &Value,
    pipeline_id: Option<&str>,
    chosen_type: Option<&Value>,
    added_values: &[Value],
) -> Outcome<Value> {
    let project_id = work_project_id(store, conversation)?;
    match text(proposal, "action") {
        Some("new_feature") => {
            if added_values.is_empty() {
                return apply_new_feature(
                    store,
                    warn,
                    &project_id,
                    proposal,
                    pipeline_id,
                    &json!({}),
                );
            }
            let mut stories: Vec<Value> = field(proposal, "stories")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let children = core_schemas_refine_rs::port::children_from_stories(stories.clone())
                .map_err(thrown)?;
            for entry in added_values {
                let row = field(entry, "row");
                let Some(index) = row_index(row)
                    .filter(|index| *index < stories.len() && *index < children.len())
                else {
                    return Ok(no_such_row(row));
                };
                let title = template(field(&stories[index], "title"));
                let judged = match added_values_for(
                    store,
                    &project_id,
                    &type_of(&children[index]),
                    &title,
                    field(entry, "values").unwrap_or(&Value::Null),
                )? {
                    Ok(judged) => judged,
                    Err(reason) => return Ok(refusal(reason)),
                };
                let spec = spread(field(&stories[index], "spec"), judged);
                if let Value::Object(story) = &mut stories[index] {
                    story.insert("spec".into(), spec);
                }
            }
            let mut submitted = proposal.clone();
            if let Value::Object(fields) = &mut submitted {
                fields.insert("stories".into(), Value::Array(stories));
            }
            apply_new_feature(
                store,
                warn,
                &project_id,
                &submitted,
                pipeline_id,
                &json!({}),
            )
        }
        Some("new_story" | "new_bug") => {
            let mut handed = handed_over(proposal);
            if let (Some(chosen), Value::Object(fields)) = (chosen_type, &mut handed) {
                fields.insert("type".into(), chosen.clone());
            }
            let mut spec = field(&handed, "spec").cloned().unwrap_or(Value::Null);
            for entry in added_values {
                let row = field(entry, "row");
                if row.and_then(Value::as_f64) != Some(0.0) {
                    return Ok(no_such_row(row));
                }
                let judged = match added_values_for(
                    store,
                    &project_id,
                    field(&handed, "type").unwrap_or(&Value::Null),
                    &template(field(&handed, "title")),
                    field(entry, "values").unwrap_or(&Value::Null),
                )? {
                    Ok(judged) => judged,
                    Err(reason) => return Ok(refusal(reason)),
                };
                spec = spread(Some(&spec), judged);
            }
            if let Value::Object(fields) = &mut handed {
                fields.insert("spec".into(), spec);
            }
            apply_new_item(store, warn, &project_id, &handed, pipeline_id, &json!({}))
        }
        Some(action @ ("amend" | "reorder")) => {
            if !added_values.is_empty() {
                return Ok(refusal(
                    "This proposal creates nothing, so there are no fields to set on it.",
                ));
            }
            if action == "amend" {
                apply_amendment(store, proposal)
            } else {
                apply_reorder(store, warn, proposal)
            }
        }
        // The schema admits no other action; the TypeScript's switch would answer `undefined` and
        // its caller fail reading `ok` off it.
        _ => Err(Thrown(
            "Cannot read properties of undefined (reading 'ok')".to_owned(),
        )),
    }
}

/// A branch a single-item proposal names (`base_branch`, `existing_branch`), trimmed, and none
/// where blank or where the proposal is not a story's.
fn story_branch(proposal: &Value, key: &str) -> Option<String> {
    if text(proposal, "action") != Some("new_story") {
        return None;
    }
    let named = crate::ported::js_trim(text(proposal, key)?);
    (!named.is_empty()).then(|| named.to_owned())
}

/// `proposalBaseBranch(proposal)` (EO-364).
pub(crate) fn proposal_base_branch(proposal: &Value) -> Option<String> {
    story_branch(proposal, "base_branch")
}

/// `proposalExistingBranch(proposal)` (EO-365).
pub(crate) fn proposal_existing_branch(proposal: &Value) -> Option<String> {
    story_branch(proposal, "existing_branch")
}

/// `specFor(proposal)`: a story's criteria and the paths it touches; a bug's four reproduction
/// fields and its criteria.
fn spec_for(proposal: &Value) -> Value {
    let keys: &[&str] = if text(proposal, "action") == Some("new_story") {
        &["acceptance_criteria", "touches"]
    } else {
        &[
            "steps_to_reproduce",
            "expected",
            "actual",
            "environment",
            "acceptance_criteria",
        ]
    };
    let mut spec = Map::new();
    for key in keys {
        if let Some(value) = field(proposal, key) {
            spec.insert((*key).to_owned(), value.clone());
        }
    }
    Value::Object(spec)
}

/// `handedOver(proposal)`: a `new_story` or `new_bug` proposal as one item handed to EO complete.
pub fn handed_over(proposal: &Value) -> Value {
    let story = text(proposal, "action") == Some("new_story");
    let mut handed = Map::new();
    handed.insert(
        "type".into(),
        json!({ "packSlug": "developer", "slug": if story { "story" } else { "bug" } }),
    );
    for key in ["title", "body"] {
        if let Some(value) = field(proposal, key) {
            handed.insert(key.into(), value.clone());
        }
    }
    handed.insert("spec".into(), spec_for(proposal));
    handed.insert(
        "depends_on".into(),
        if story {
            field(proposal, "depends_on")
                .cloned()
                .unwrap_or_else(|| json!([]))
        } else {
            json!([])
        },
    );
    for key in ["parent", "pipeline", "repository"] {
        if let Some(value) = field(proposal, key) {
            handed.insert(key.into(), value.clone());
        }
    }
    if let Some(base) = proposal_base_branch(proposal) {
        handed.insert("baseBranch".into(), json!(base));
    }
    if let Some(existing) = proposal_existing_branch(proposal) {
        handed.insert("existingBranch".into(), json!(existing));
    }
    if let Some(reference) = named_reference(field(proposal, "reference")) {
        handed.insert("reference".into(), json!(reference));
    }
    for key in ["reviewers", "priority"] {
        if let Some(value) = field(proposal, key) {
            handed.insert(key.into(), value.clone());
        }
    }
    Value::Object(handed)
}

/// `onlyChangesPriority(proposal)`: an amendment that changes nothing but `priority`.
pub(crate) fn only_changes_priority(proposal: &Value) -> bool {
    ["title", "body", "acceptance_criteria"]
        .iter()
        .all(|key| field(proposal, key).is_none())
}

/// `acceptanceCriteriaOf(item)`: the strings of its spec's `acceptance_criteria`.
fn acceptance_criteria_of(item: &Value) -> Vec<String> {
    field(item, "spec")
        .and_then(|spec| field(spec, "acceptance_criteria"))
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `describeFields(item)`: what an amendment can touch, for a before and after.
fn describe_fields(item: &Value) -> Vec<(&'static str, String)> {
    vec![
        ("Title", template(field(item, "title"))),
        (
            "Description",
            match field(item, "body") {
                None | Some(Value::Null) => String::new(),
                body => template(body),
            },
        ),
        (
            "Acceptance criteria",
            acceptance_criteria_of(item).join("\n"),
        ),
        ("Priority", template(field(item, "priority"))),
    ]
}

/// `diffLines(before, after)`.
fn diff_lines(before: &[(&str, String)], after: &[(&str, String)]) -> Vec<String> {
    let or_empty = |value: &str| {
        if value.is_empty() {
            "_(empty)_".to_owned()
        } else {
            value.to_owned()
        }
    };
    before
        .iter()
        .zip(after)
        .filter(|((_, was), (_, is))| was != is)
        .map(|((name, was), (_, is))| format!("- **{name}:** {} → {}", or_empty(was), or_empty(is)))
        .collect()
}

/// `updateItem(db, id, patch)` for an amendment's `title`, `body`, `priority` and `spec`, with
/// `updatedAt` now; the item as it is afterwards.
fn update_item(store: &Store, item_id: &str, patch: &Map<String, Value>) -> Outcome<Value> {
    let now = store.now();
    let mut sets = vec!["updated_at = ?1".to_owned()];
    let mut values = vec![rusqlite::types::Value::Integer(now)];
    for (key, column) in [
        ("title", "title"),
        ("body", "body"),
        ("priority", "priority"),
        ("spec", "spec"),
    ] {
        if let Some(value) = patch.get(key) {
            values.push(if key == "spec" {
                json_text(value)
            } else {
                bind(value)
            });
            sets.push(format!("{column} = ?{}", values.len()));
        }
    }
    values.push(rusqlite::types::Value::Text(item_id.to_owned()));
    let query = format!(
        "UPDATE items SET {} WHERE items.id = ?{}",
        sets.join(", "),
        values.len()
    );
    store.write(|transaction| {
        transaction.execute(&query, rusqlite::params_from_iter(values))?;
        Ok(())
    })?;
    get_item(store, item_id)?.ok_or_else(|| Thrown(format!("no item {item_id} to update")))
}

/// `applyAmendment(db, proposal)`: the item changed, and why said on its own thread.
fn apply_amendment(store: &Store, proposal: &Value) -> Outcome<Value> {
    let key = template(field(proposal, "item"));
    let Some(item) = get_item_by_key(store, &key)? else {
        return Ok(refusal(format!("There is no ticket {key}.")));
    };
    let change = if field(proposal, "priority").is_some() && only_changes_priority(proposal) {
        "priority"
    } else {
        "content"
    };
    if let Some(refused) = refuse_if_untouchable(store, &item, change)? {
        return Ok(refusal(refused));
    }
    let before = describe_fields(&item);
    let mut patch = Map::new();
    for key in ["title", "body", "priority"] {
        if let Some(value) = field(proposal, key) {
            patch.insert(key.into(), value.clone());
        }
    }
    if let Some(criteria) = field(proposal, "acceptance_criteria") {
        let mut more = Map::new();
        more.insert("acceptance_criteria".into(), criteria.clone());
        patch.insert(
            "spec".into(),
            spread(field(&item, "spec").filter(|spec| spec.is_object()), more),
        );
    }
    let item_id = template(field(&item, "id"));
    update_item(store, &item_id, &patch)?;
    let after = get_item(store, &item_id)?.ok_or_else(|| {
        Thrown("Cannot read properties of undefined (reading 'title')".to_owned())
    })?;
    let mut body = vec![
        format!(
            "Changed from a conversation: {}",
            template(field(proposal, "why"))
        ),
        String::new(),
    ];
    body.extend(diff_lines(&before, &describe_fields(&after)));
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "kind": "decision",
            "body": body.join("\n"),
        }),
    )?;
    Ok(json!({ "ok": true, "created": [], "changed": [after] }))
}

/// `reorderOnTheRecordLine(itemKey)`: why a reorder card was not applied on this desktop.
fn reorder_on_the_record_line(item_key: &str) -> String {
    format!(
        "{item_key} is on a project your organisation's record holds, so what it waits for is changed there, and this desktop did not change it."
    )
}

/// `applyReorder(db, proposal)`: the shared change to what an item waits for (EO-600), judged
/// whole before anything is written; refused on an item the organisation's record holds.
fn apply_reorder(store: &Store, warn: ReachedGateWarning<'_>, proposal: &Value) -> Outcome<Value> {
    let key = template(field(proposal, "item"));
    let Some(item) = get_item_by_key(store, &key)? else {
        return Ok(refusal(format!("There is no ticket {key}.")));
    };
    let item_id = template(field(&item, "id"));
    if store.is_replica(Some(&item_id)) {
        return Ok(refusal(reorder_on_the_record_line(&template(field(
            &item, "key",
        )))));
    }
    let request = json!({
        "add": field(proposal, "add_depends_on").cloned().unwrap_or_else(|| json!([])),
        "remove": field(proposal, "remove_depends_on").cloned().unwrap_or_else(|| json!([])),
    });
    let header = format!(
        "Reordered from a conversation: {}",
        template(field(proposal, "why"))
    );
    let changed = change_item_dependencies(store, warn, &item, &request, &header)?;
    if field(&changed, "ok") != Some(&Value::Bool(true)) {
        return Ok(json!({
            "ok": false,
            "reason": field(&changed, "reason").cloned().unwrap_or(Value::Null),
        }));
    }
    let warnings: Vec<Value> = field(&changed, "applied")
        .and_then(|applied| field(applied, "warnings"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let after = get_item(store, &item_id)?.unwrap_or(Value::Null);
    let mut result = Map::new();
    result.insert("ok".into(), Value::Bool(true));
    result.insert("created".into(), json!([]));
    result.insert("changed".into(), json!([after]));
    if !warnings.is_empty() {
        result.insert("warnings".into(), Value::Array(warnings));
    }
    Ok(Value::Object(result))
}

/// `reorderOnTheRecord(db, conversation, proposalCommentId)`: a reorder card on an item the
/// organisation's record holds, as `{ item, proposal }`, or `None` for any other card.
pub fn reorder_on_the_record(
    store: &Store,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Option<Value>> {
    let Some(proposal) = proposal_of_comment(store, conversation, comment_id, None)? else {
        return Ok(None);
    };
    if text(&proposal, "action") != Some("reorder") {
        return Ok(None);
    }
    let Some(item) = get_item_by_key(store, &template(field(&proposal, "item")))? else {
        return Ok(None);
    };
    if !store.is_replica(text(&item, "id")) {
        return Ok(None);
    }
    Ok(Some(json!({ "item": item, "proposal": proposal })))
}
