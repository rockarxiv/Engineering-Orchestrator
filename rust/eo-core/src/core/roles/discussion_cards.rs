//! A conversation's proposal as a person reads it before approving (`roles/discussion.ts`,
//! EO-188, EO-364, EO-365, EO-407, EO-408, EO-568, EO-735, EO-739, EO-743): the card's body, or
//! why there is no card (`renderProposal`); its rows (`summariseProposal`); and what the rows leave
//! out (`describeProposal`).
//!
//! The one renderer the assistant's room posts through, so "is this buildable" has one answer: the
//! cycle check over a plan's merged graph, and each reference a proposal names, are judged here as
//! they are at approval, and a card that could only be refused is posted as a refusal with no
//! button (invariant 8). The rows read the proposal through the functions the apply path builds
//! from (`childrenFromStories`, `mergeRefineEdges`, `handedOver`), so a row is an item approval
//! would file.

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Store};

use super::dependency_change::dependency_on_item;
use super::discussion_apply::{
    named_reference, proposed_reviewers, reference_refusal, refusal, resolve_placement,
};
use super::discussion_proposals::{
    added_fields_of, handed_over, only_changes_priority, proposal_base_branch,
    proposal_existing_branch, work_project_id,
};
use super::guards::refuse_if_untouchable;
use super::item_create::{get_item_by_key, resolve_type, type_label};
use super::refine::{base_branch_line, build_proposal, existing_branch_line, merge_refine_edges};
use super::refine_apply::type_of;
use super::{field, number, same, template, text, thrown};

/// The strings of a list a proposal holds.
fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|entries| entries.iter().map(|entry| template(Some(entry))).collect())
        .unwrap_or_default()
}

/// `priorityLines(priority)`: nothing at 0 or none, else the level's name (EO-568).
fn priority_lines(priority: Option<&Value>) -> Outcome<Vec<String>> {
    let Some(priority) = priority.and_then(Value::as_f64) else {
        return Ok(Vec::new());
    };
    if priority == 0.0 {
        return Ok(Vec::new());
    }
    let label = core_schemas_priority_rs::port::priority_label(priority).map_err(thrown)?;
    Ok(vec![format!("_Priority: {label}_")])
}

/// `referenceLines(reference)` (EO-739).
fn reference_lines(reference: Option<&str>) -> Vec<String> {
    reference.map_or_else(Vec::new, |reference| {
        vec![format!("_Reference: `{reference}`_")]
    })
}

/// `reviewersLines(reviewers)` (EO-743).
fn reviewers_lines(reviewers: Option<&Value>) -> Vec<String> {
    let Some(reviewers) = reviewers else {
        return Vec::new();
    };
    let handles = strings(Some(reviewers));
    vec![if handles.is_empty() {
        "_Reviewers: nobody_".to_owned()
    } else {
        format!(
            "_Reviewers: {}_",
            handles
                .iter()
                .map(|handle| format!("`{handle}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }]
}

/// `shownReviewers(sent)`: the reviewers as they would be stored, or as sent where
/// `normaliseReviewers` refuses them; none where none were sent.
fn shown_reviewers(sent: Option<&Value>) -> Option<Value> {
    let sent = sent?;
    match proposed_reviewers("", Some(sent)) {
        Ok(Some(reviewers)) => Some(reviewers),
        _ => Some(Value::Array(sent.as_array().cloned().unwrap_or_default())),
    }
}

/// `notAContainer(parent)`.
fn not_a_container(parent: &Value) -> String {
    format!(
        "{} is a {}, which is not a container, so nothing can be filed under it.",
        template(field(parent, "key")),
        template(field(parent, "type"))
    )
}

/// `missingReference(db, conversation, proposal)`: a parent or a dependency that is not here, or
/// is on another project, or a parent that holds no work.
fn missing_reference(
    store: &Store,
    conversation: &Value,
    proposal: &Value,
) -> Outcome<Option<String>> {
    let mut keys: Vec<String> = field(proposal, "parent")
        .map(|parent| vec![template(Some(parent))])
        .unwrap_or_default();
    if text(proposal, "action") == Some("new_story") {
        keys.extend(strings(field(proposal, "depends_on")));
    }
    for key in &keys {
        let Some(item) = get_item_by_key(store, key)? else {
            return Ok(Some(format!(
                "This proposal refers to {key}, which does not exist on this project."
            )));
        };
        let project = field(&item, "projectId");
        if !same(project, field(conversation, "projectId"))
            && !same(project, Some(&work_project_id(store, conversation)?))
        {
            return Ok(Some(format!("{key} is on a different project.")));
        }
    }
    if let Some(parent) = field(proposal, "parent") {
        let parent = get_item_by_key(store, &template(Some(parent)))?.unwrap_or(Value::Null);
        if field(&parent, "container") != Some(&Value::Bool(true)) {
            return Ok(Some(not_a_container(&parent)));
        }
    }
    Ok(None)
}

/// A rendered card: `{ ok: true, body }`.
fn rendered(lines: &[String]) -> Value {
    json!({ "ok": true, "body": lines.join("\n") })
}

/// A branch a story names that git would not take, in `renderProposal`'s words.
fn unusable_branch(title: &str, which: &str, branch: Option<&str>) -> Option<String> {
    let problem = crate::core::jobs::branch::branch_name_problem(branch?)?;
    Some(format!(
        "\"{title}\" names {which} EO cannot use. {problem}"
    ))
}

/// `renderProposal(db, conversation, proposal)`: the card a person reads before approving, or why
/// there is none.
pub fn render_proposal(store: &Store, conversation: &Value, proposal: &Value) -> Outcome<Value> {
    let title = template(field(proposal, "title"));
    let reference = named_reference(field(proposal, "reference"));
    // The reference and reviewers of a proposal that creates work, judged as approval judges them.
    let judged = || -> Result<Option<Value>, String> {
        if let Some(refused) = reference_refusal(&title, reference.as_deref()) {
            return Err(refused);
        }
        proposed_reviewers(&title, field(proposal, "reviewers"))
    };
    match text(proposal, "action") {
        Some("new_feature") => {
            let stories: Vec<Value> = field(proposal, "stories")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let children =
                core_schemas_refine_rs::port::children_from_stories(stories).map_err(thrown)?;
            let plan =
                match build_proposal(store, &work_project_id(store, conversation)?, &children)? {
                    Ok(plan) => plan,
                    Err(reason) => return Ok(refusal(reason)),
                };
            let reviewers = match judged() {
                Ok(reviewers) => reviewers,
                Err(reason) => return Ok(refusal(reason)),
            };
            let mut lines = vec![format!("**{title}** — a new feature.")];
            lines.extend(priority_lines(field(proposal, "priority"))?);
            lines.extend(reference_lines(reference.as_deref()));
            lines.extend(reviewers_lines(reviewers.as_ref()));
            lines.push(String::new());
            lines.push(template(field(proposal, "understanding")));
            lines.push(String::new());
            lines.push(plan);
            Ok(rendered(&lines))
        }
        Some("new_story") => {
            let under = under(proposal);
            let depends_on = strings(field(proposal, "depends_on"));
            let after = if depends_on.is_empty() {
                String::new()
            } else {
                format!("\n\n_Waits for {}._", depends_on.join(", "))
            };
            if let Some(missing) = missing_reference(store, conversation, proposal)? {
                return Ok(refusal(missing));
            }
            let base = proposal_base_branch(proposal);
            if let Some(refused) = unusable_branch(&title, "a base branch", base.as_deref()) {
                return Ok(refusal(refused));
            }
            let existing = proposal_existing_branch(proposal);
            if let Some(refused) =
                unusable_branch(&title, "an existing branch", existing.as_deref())
            {
                return Ok(refusal(refused));
            }
            let reviewers = match judged() {
                Ok(reviewers) => reviewers,
                Err(reason) => return Ok(refusal(reason)),
            };
            let mut lines = vec![
                format!("A new story{under}."),
                String::new(),
                format!("**{title}**"),
            ];
            lines.extend(priority_lines(field(proposal, "priority"))?);
            lines.extend(reference_lines(reference.as_deref()));
            lines.extend(reviewers_lines(reviewers.as_ref()));
            lines.push(String::new());
            lines.push(template(field(proposal, "body")));
            lines.push(String::new());
            lines.extend(
                strings(field(proposal, "acceptance_criteria"))
                    .iter()
                    .map(|criterion| format!("- {criterion}")),
            );
            lines.push(after);
            if let Some(base) = &base {
                lines.push(String::new());
                lines.push(base_branch_line(base));
            }
            if let Some(existing) = &existing {
                lines.push(String::new());
                lines.push(existing_branch_line(existing));
            }
            Ok(rendered(&lines))
        }
        Some("new_bug") => {
            let under = under(proposal);
            if let Some(missing) = missing_reference(store, conversation, proposal)? {
                return Ok(refusal(missing));
            }
            let reviewers = match judged() {
                Ok(reviewers) => reviewers,
                Err(reason) => return Ok(refusal(reason)),
            };
            let mut lines = vec![
                format!("A new bug{under}."),
                String::new(),
                format!("**{title}**"),
            ];
            lines.extend(priority_lines(field(proposal, "priority"))?);
            lines.extend(reference_lines(reference.as_deref()));
            lines.extend(reviewers_lines(reviewers.as_ref()));
            for (heading, key) in [
                ("", "body"),
                ("**Steps to reproduce:** ", "steps_to_reproduce"),
                ("**Expected:** ", "expected"),
                ("**Actual:** ", "actual"),
                ("**Environment:** ", "environment"),
            ] {
                lines.push(String::new());
                lines.push(format!("{heading}{}", template(field(proposal, key))));
            }
            let criteria = strings(field(proposal, "acceptance_criteria"));
            if !criteria.is_empty() {
                lines.push(String::new());
                lines.push("**Acceptance criteria:**".to_owned());
                lines.push(String::new());
                lines.extend(criteria.iter().map(|criterion| format!("- {criterion}")));
            }
            Ok(rendered(&lines))
        }
        Some("amend") => {
            let key = template(field(proposal, "item"));
            let Some(item) = get_item_by_key(store, &key)? else {
                return Ok(refusal(format!(
                    "There is no ticket {key}, so there is nothing to change."
                )));
            };
            let change = if only_changes_priority(proposal) {
                "priority"
            } else {
                "content"
            };
            if let Some(refused) = refuse_if_untouchable(store, &item, change)? {
                return Ok(refusal(refused));
            }
            let mut lines = vec![
                format!(
                    "A change to **{} — {}**.",
                    template(field(&item, "key")),
                    template(field(&item, "title"))
                ),
                String::new(),
                format!("_{}_", template(field(proposal, "why"))),
                String::new(),
            ];
            if let Some(changed) = field(proposal, "title") {
                lines.push(format!(
                    "**Title:** {} → {}",
                    template(field(&item, "title")),
                    template(Some(changed))
                ));
                lines.push(String::new());
            }
            if let Some(body) = field(proposal, "body") {
                lines.push("**Description →**".to_owned());
                lines.push(String::new());
                lines.push(template(Some(body)));
                lines.push(String::new());
            }
            if let Some(criteria) = field(proposal, "acceptance_criteria") {
                lines.push("**Acceptance criteria →**".to_owned());
                lines.push(String::new());
                lines.extend(
                    strings(Some(criteria))
                        .iter()
                        .map(|criterion| format!("- {criterion}")),
                );
                lines.push(String::new());
            }
            if let Some(priority) = field(proposal, "priority") {
                lines.push(format!(
                    "**Priority:** {} → {}",
                    template(field(&item, "priority")),
                    template(Some(priority))
                ));
                lines.push(String::new());
            }
            Ok(rendered(&lines))
        }
        Some("reorder") => {
            let key = template(field(proposal, "item"));
            let Some(item) = get_item_by_key(store, &key)? else {
                return Ok(refusal(format!(
                    "There is no ticket {key}, so there is nothing to reorder."
                )));
            };
            if let Some(refused) = refuse_if_untouchable(store, &item, "content")? {
                return Ok(refusal(refused));
            }
            let mut lines = vec![
                format!(
                    "A change to what **{}** waits for.",
                    template(field(&item, "key"))
                ),
                String::new(),
                format!("_{}_", template(field(proposal, "why"))),
                String::new(),
            ];
            let add = strings(field(proposal, "add_depends_on"));
            if !add.is_empty() {
                lines.push(format!("Now waits for: {}", add.join(", ")));
            }
            let remove = strings(field(proposal, "remove_depends_on"));
            if !remove.is_empty() {
                lines.push(format!("No longer waits for: {}", remove.join(", ")));
            }
            Ok(rendered(&lines))
        }
        // The schema admits no other action; the TypeScript's switch answers `undefined`.
        _ => Ok(eo_js::undefined_value()),
    }
}

/// ` under KEY`, where a proposal names a parent.
fn under(proposal: &Value) -> String {
    match field(proposal, "parent") {
        Some(Value::String(parent)) if !parent.is_empty() => format!(" under {parent}"),
        _ => String::new(),
    }
}

/// `listOf(parts)`: "a", "a and b", "a; b and c".
fn list_of(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join("; ")),
    }
}

/// `labelOf(name)`: the label of the type a name resolves to here, else the name's slug.
fn label_of(store: &Store, project_id: &Value, name: &Value) -> Outcome<Value> {
    match resolve_type(store, project_id, name)? {
        Ok(found) => Ok(Value::String(type_label(store, &found.id)?)),
        Err(_) => Ok(match name {
            Value::String(_) => name.clone(),
            other => field(other, "slug").cloned().unwrap_or(Value::Null),
        }),
    }
}

/// `existing(key)`: an item named by key, with its title where it is still here.
fn existing(store: &Store, key: &str) -> Outcome<Value> {
    let title = get_item_by_key(store, key)?
        .and_then(|item| field(&item, "title").cloned())
        .unwrap_or_else(|| json!(key));
    Ok(json!({ "key": key, "title": title }))
}

/// A change row: the item it is about, by key, and what approving does to it.
fn change_row(store: &Store, proposal: &Value, change: String) -> Outcome<Value> {
    let key = template(field(proposal, "item"));
    let item = get_item_by_key(store, &key)?;
    let of = |name: &str| {
        item.as_ref()
            .and_then(|item| field(item, name).cloned())
            .unwrap_or(Value::Null)
    };
    Ok(json!({
        "container": null,
        "rows": [{
            "kind": "change",
            "itemId": of("id"),
            "itemKey": field(proposal, "item").cloned().unwrap_or(Value::Null),
            "itemTitle": of("title"),
            "change": change,
        }],
    }))
}

/// `summariseProposal(db, conversation, proposal)`: the proposal as its card's rows (EO-407).
pub fn summarise_proposal(store: &Store, conversation: &Value, proposal: &Value) -> Outcome<Value> {
    let project_id = work_project_id(store, conversation)?;
    match text(proposal, "action") {
        Some("new_feature") => {
            let stories: Vec<Value> = field(proposal, "stories")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let children = core_schemas_refine_rs::port::children_from_stories(stories.clone())
                .map_err(thrown)?;
            let (edges, _) = merge_refine_edges(&children)?;
            let mut container = Map::new();
            container.insert(
                "title".into(),
                field(proposal, "title").cloned().unwrap_or(Value::Null),
            );
            container.insert(
                "typeLabel".into(),
                label_of(
                    store,
                    &project_id,
                    &json!({ "packSlug": "developer", "slug": "feature" }),
                )?,
            );
            if let Some(priority) = field(proposal, "priority") {
                container.insert("priority".into(), priority.clone());
            }
            if let Some(reference) = named_reference(field(proposal, "reference")) {
                container.insert("reference".into(), json!(reference));
            }
            if let Some(reviewers) = shown_reviewers(field(proposal, "reviewers")) {
                container.insert("reviewers".into(), reviewers);
            }
            let mut rows = Vec::new();
            for (index, child) in children.iter().enumerate() {
                let waits_on: Vec<Value> = edges
                    .iter()
                    .filter(|edge| edge.from == index)
                    .filter_map(|edge| {
                        let to = edge.to.as_f64()?;
                        let other = (to >= 0.0 && to.fract() == 0.0)
                            .then(|| children.get(format!("{to:.0}").parse::<usize>().ok()?))
                            .flatten()?;
                        Some(json!({ "key": null, "title": field(other, "title").cloned().unwrap_or(Value::Null) }))
                    })
                    .collect();
                let mut row = Map::new();
                row.insert("kind".into(), json!("new"));
                row.insert(
                    "title".into(),
                    field(child, "title").cloned().unwrap_or(Value::Null),
                );
                row.insert(
                    "typeLabel".into(),
                    label_of(store, &project_id, &type_of(child))?,
                );
                row.insert(
                    "acceptanceCriteria".into(),
                    stories
                        .get(index)
                        .and_then(|story| field(story, "acceptance_criteria"))
                        .cloned()
                        .unwrap_or_else(|| json!([])),
                );
                row.insert("waitsOn".into(), Value::Array(waits_on));
                row.insert("under".into(), Value::Null);
                if let Some(priority) = field(child, "priority") {
                    row.insert("priority".into(), priority.clone());
                }
                rows.push(Value::Object(row));
            }
            Ok(json!({ "container": container, "rows": rows }))
        }
        Some("new_story" | "new_bug") => {
            let handed = handed_over(proposal);
            let criteria: Vec<Value> = field(&handed, "spec")
                .and_then(|spec| field(spec, "acceptance_criteria"))
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|entry| entry.is_string())
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let mut waits_on = Vec::new();
            for entry in field(&handed, "depends_on")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let (reference, _) = dependency_on_item(entry);
                waits_on.push(existing(store, &template(Some(&reference)))?);
            }
            let mut row = Map::new();
            row.insert("kind".into(), json!("new"));
            row.insert(
                "title".into(),
                field(&handed, "title").cloned().unwrap_or(Value::Null),
            );
            row.insert(
                "typeLabel".into(),
                label_of(
                    store,
                    &project_id,
                    field(&handed, "type").unwrap_or(&Value::Null),
                )?,
            );
            row.insert("acceptanceCriteria".into(), Value::Array(criteria));
            row.insert("waitsOn".into(), Value::Array(waits_on));
            row.insert(
                "under".into(),
                match field(&handed, "parent") {
                    None => Value::Null,
                    Some(parent) => existing(store, &template(Some(parent)))?,
                },
            );
            for key in ["priority", "reference"] {
                if let Some(value) = field(&handed, key) {
                    row.insert(key.into(), value.clone());
                }
            }
            if field(&handed, "reviewers").is_some() {
                row.insert(
                    "reviewers".into(),
                    shown_reviewers(field(&handed, "reviewers")).unwrap_or_else(|| json!([])),
                );
            }
            Ok(json!({ "container": null, "rows": [row] }))
        }
        Some("amend") => {
            let mut parts = Vec::new();
            if let Some(title) = field(proposal, "title") {
                parts.push(format!("the title, to “{}”", template(Some(title))));
            }
            if field(proposal, "body").is_some() {
                parts.push("the description".to_owned());
            }
            if let Some(criteria) = field(proposal, "acceptance_criteria") {
                let count = criteria.as_array().map_or(0, Vec::len);
                parts.push(format!(
                    "the acceptance criteria ({})",
                    number(f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
                ));
            }
            if let Some(priority) = field(proposal, "priority") {
                parts.push(format!("the priority, to {}", template(Some(priority))));
            }
            change_row(store, proposal, format!("Changes {}.", list_of(&parts)))
        }
        Some("reorder") => {
            let mut parts = Vec::new();
            let add = strings(field(proposal, "add_depends_on"));
            if !add.is_empty() {
                parts.push(format!("Now waits for {}.", add.join(", ")));
            }
            let remove = strings(field(proposal, "remove_depends_on"));
            if !remove.is_empty() {
                parts.push(format!("No longer waits for {}.", remove.join(", ")));
            }
            change_row(store, proposal, parts.join(" "))
        }
        _ => Ok(eo_js::undefined_value()),
    }
}

/// `describeProposal(db, conversation, proposal)`: each new item's description, the fields its
/// project added to its type, and the pipeline and step approval would land it on (EO-408).
pub fn describe_proposal(store: &Store, conversation: &Value, proposal: &Value) -> Outcome<Value> {
    if matches!(text(proposal, "action"), Some("amend" | "reorder")) {
        return Ok(json!({ "descriptions": [], "addedFields": [], "landsOn": null }));
    }
    let project_id = work_project_id(store, conversation)?;
    let placement = resolve_placement(store, &project_id, None, text(proposal, "pipeline"))?;
    let lands_on = if field(&placement, "problem").is_some() {
        Value::Null
    } else {
        let pipeline_id = field(&placement, "pipelineId")
            .cloned()
            .unwrap_or(Value::Null);
        let step_id = field(&placement, "entryStepId")
            .cloned()
            .unwrap_or(Value::Null);
        store.read(|connection| {
            use crate::core::store::sql::{bind, first, js};
            let pipeline = first(
                connection,
                "SELECT name FROM pipelines WHERE pipelines.id = ?1",
                &[bind(&pipeline_id)],
            )?;
            let step = first(
                connection,
                "SELECT name FROM pipeline_steps WHERE (pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NULL) AND pipeline_steps.id = ?2",
                &[bind(&pipeline_id), bind(&step_id)],
            )?;
            Ok(match (pipeline, step) {
                (Some(pipeline), Some(step)) => {
                    json!({ "pipelineName": js(&pipeline[0]), "stepName": js(&step[0]) })
                }
                _ => Value::Null,
            })
        })?
    };
    if text(proposal, "action") == Some("new_feature") {
        let stories: Vec<Value> = field(proposal, "stories")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let children =
            core_schemas_refine_rs::port::children_from_stories(stories).map_err(thrown)?;
        let mut added = Vec::new();
        for child in &children {
            added.push(Value::Array(added_fields_of(
                store,
                &project_id,
                &type_of(child),
            )?));
        }
        return Ok(json!({
            "descriptions": children.iter().map(|child| field(child, "body").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
            "addedFields": added,
            "landsOn": lands_on,
        }));
    }
    let handed = handed_over(proposal);
    Ok(json!({
        "descriptions": [field(&handed, "body").cloned().unwrap_or(Value::Null)],
        "addedFields": [added_fields_of(store, &project_id, field(&handed, "type").unwrap_or(&Value::Null))?],
        "landsOn": lands_on,
    }))
}
