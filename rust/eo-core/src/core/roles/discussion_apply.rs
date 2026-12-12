//! New work a conversation files (`roles/discussion.ts`, KAN-147, EO-123, EO-124, EO-440,
//! EO-441, EO-739, EO-743, EO-777, EO-780): which pipeline it lands on (`resolvePlacement`,
//! `proposedPipelineProblem`), one item handed over complete (`applyNewItem`, with
//! `resolveDependsOn` and `addEdge`), and a plan with its feature (`applyNewFeature`).
//!
//! Every guard ends in a sentence the caller says in the thread (invariant 8), and a refusal made
//! before anything is written leaves nothing behind. A plan is refused whole: what
//! `applyApprovedProposal` would refuse once its feature exists is asked first, so the feature,
//! its pinned understanding and its decisions are written only for a plan that will be built.
//! (The TypeScript writes the feature and its comments first and rolls them back; it has
//! announced the comments by then, which this does not do — the recording marks those calls.)
//!
//! The pipelines here are those of the project the work is filed on (`listPipelines`) with a
//! step on the board; this is pipeline placement, not a machine's (`core-placement-rs` is the
//! latter and has nothing to say here).

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bound, first, js};
use crate::core::store::{Outcome, Store, comments, refuse};

use super::dependency_change::{
    ReachedGateWarning, add_edge, dependency_on_item, gate_warnings, post_gate_warnings,
};
use super::item_create::{
    Landing, create_item, get_item_by_jira_key, get_item_by_key, judge_creation, project_members,
    resolve_type, story_branch_refusal, story_git_state, type_label,
};
use super::item_dependencies::judge_gate;
use super::refine::build_proposal;
use super::refine_apply::{Placement, prepare, write};
use super::spec_issues::{format_issues, spec_issues};
use super::{field, same, template, text, thrown};

/// A pipeline work can be placed on.
struct Pipeline {
    id: String,
    name: String,
    entry_step_id: Value,
}

/// `placeablePipelines(db, projectId)`: the project's pipelines (`listPipelines`), each with at
/// least one step on the board.
fn placeable_pipelines(
    connection: &Connection,
    project_id: &Value,
) -> rusqlite::Result<Vec<Pipeline>> {
    let scope = crate::ported::pipelines::PipelineScope::Project(project_id.as_str());
    let ids = crate::ported::pipelines::listed_pipeline_ids(connection, scope).map_err(refuse)?;
    let mut placeable = Vec::new();
    for id in ids {
        let on_board = all(
            connection,
            "SELECT off_board FROM pipeline_steps WHERE (pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NULL) ORDER BY pipeline_steps.position ASC",
            &[bound(&id)],
        )?
        .iter()
        .any(|row| !crate::core::store::sql::boolean(&row[0]));
        if !on_board {
            continue;
        }
        let Some(row) = first(
            connection,
            "SELECT name, entry_step_id FROM pipelines WHERE pipelines.id = ?1",
            &[bound(&id)],
        )?
        else {
            continue;
        };
        placeable.push(Pipeline {
            id,
            name: template(Some(&js(&row[0]))),
            entry_step_id: js(&row[1]),
        });
    }
    Ok(placeable)
}

/// `pipelinesListed(available)`: "Delivery (id: default), Hotfix (id: 0190…)".
fn pipelines_listed(available: &[Pipeline]) -> String {
    available
        .iter()
        .map(|pipeline| format!("{} (id: {})", pipeline.name, pipeline.id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `resolvePlacement(db, projectId, chosenId, proposedPipeline)`: `{ pipelineId, entryStepId }`,
/// or `{ problem }` with `needsPipeline` or `unknownPipeline` where those are why.
pub fn resolve_placement(
    store: &Store,
    project_id: &Value,
    chosen_id: Option<&str>,
    proposed: Option<&str>,
) -> Outcome<Value> {
    let available = store.read(|connection| placeable_pipelines(connection, project_id))?;
    if available.is_empty() {
        return Ok(
            json!({ "problem": "This project has no pipeline for work to flow through yet." }),
        );
    }
    let by_choice =
        chosen_id.and_then(|chosen| available.iter().find(|pipeline| pipeline.id == chosen));
    let by_proposal = proposed.and_then(|value| {
        let wanted = crate::ported::js_trim(value);
        available
            .iter()
            .find(|pipeline| pipeline.name.to_lowercase() == wanted.to_lowercase())
            .or_else(|| available.iter().find(|pipeline| pipeline.id == wanted))
    });
    if by_choice.is_none()
        && let Some(value) = proposed
        && by_proposal.is_none()
    {
        return Ok(json!({
            "problem": format!(
                "This project has no pipeline called \"{}\". It has: {}.",
                crate::ported::js_trim(value),
                pipelines_listed(&available)
            ),
            "unknownPipeline": true,
        }));
    }
    let only = (available.len() == 1).then(|| &available[0]);
    let Some(chosen) = by_choice.or(by_proposal).or(only) else {
        return Ok(json!({
            "problem": format!(
                "Which pipeline should this work flow through? {}",
                available.iter().map(|pipeline| pipeline.name.as_str()).collect::<Vec<_>>().join(", ")
            ),
            "needsPipeline": true,
        }));
    };
    if chosen.entry_step_id.is_null() {
        return Ok(json!({
            "problem": format!("\"{}\" does not say where work enters it. Ask the assistant to set that first.", chosen.name),
        }));
    }
    Ok(json!({ "pipelineId": chosen.id, "entryStepId": chosen.entry_step_id }))
}

/// `workProposalsOf(reply)`: the proposals that create work, each with its title and the pipeline
/// it names.
fn work_proposals_of(reply: &Value) -> Vec<(String, Option<String>)> {
    let Some(Value::Array(proposals)) = field(reply, "proposals") else {
        return Vec::new();
    };
    proposals
        .iter()
        .filter(|proposal| proposal.is_object())
        .filter(|proposal| {
            matches!(
                text(proposal, "action"),
                Some("new_feature" | "new_story" | "new_bug")
            )
        })
        .map(|proposal| {
            (
                text(proposal, "title").unwrap_or("(untitled)").to_owned(),
                text(proposal, "pipeline").map(str::to_owned),
            )
        })
        .collect()
}

/// `proposedPipelineProblem(db, projectId, reply)`: why a turn's work cannot be placed from what
/// it says, or null.
pub fn proposed_pipeline_problem(
    store: &Store,
    project_id: &Value,
    reply: &Value,
) -> Outcome<Value> {
    let mut problems = Vec::new();
    for (title, pipeline) in work_proposals_of(reply) {
        let placement = resolve_placement(store, project_id, None, pipeline.as_deref())?;
        if field(&placement, "problem").is_none() {
            continue;
        }
        if field(&placement, "unknownPipeline") == Some(&Value::Bool(true))
            && let Some(pipeline) = &pipeline
        {
            problems.push(format!(
                "The proposal \"{title}\" names the pipeline \"{pipeline}\", which is neither the name nor the id of any pipeline on this project."
            ));
        } else if field(&placement, "needsPipeline") == Some(&Value::Bool(true)) {
            problems.push(format!(
                "The proposal \"{title}\" names no pipeline, and this project has more than one."
            ));
        }
    }
    if problems.is_empty() {
        return Ok(Value::Null);
    }
    let available = store.read(|connection| placeable_pipelines(connection, project_id))?;
    problems.push(String::new());
    problems.push(format!(
        "Work can be placed on: {}.",
        pipelines_listed(&available)
    ));
    problems.push(if available.len() > 1 {
        "Set `pipeline` on each of those proposals to one of those names (an id is accepted too). Nothing was posted from this reply.".to_owned()
    } else {
        "Set `pipeline` to that name (an id is accepted too), or leave it out and the work lands there. Nothing was posted from this reply.".to_owned()
    });
    Ok(Value::String(problems.join("\n")))
}

pub(crate) fn refusal(reason: impl Into<String>) -> Value {
    json!({ "ok": false, "reason": reason.into() })
}

pub(crate) fn key_of(item: &Value) -> String {
    template(field(item, "key"))
}

/// `namedReference(value)`: trimmed, and none for a blank one.
pub(crate) fn named_reference(value: Option<&Value>) -> Option<String> {
    let named = crate::ported::js_trim(value?.as_str()?);
    (!named.is_empty()).then(|| named.to_owned())
}

/// `/\s/`: JavaScript's whitespace.
fn js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `referenceProblem(value)` (`@eo/core`'s `itemExtensions.ts`, EO-739).
pub(crate) fn reference_problem(value: &str) -> Option<String> {
    let text = crate::ported::js_trim(value);
    if text.is_empty() {
        return None;
    }
    let refused = format!(
        "\"{text}\" cannot be a Reference, because a Reference has to fit in a git branch name"
    );
    if text.chars().any(js_whitespace) {
        let which = if text.contains(' ') {
            "a space"
        } else {
            "whitespace"
        };
        return Some(format!("{refused} and it contains {which}."));
    }
    if let Some(character) = text
        .chars()
        .find(|c| matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
    {
        return Some(format!("{refused} and it contains \"{character}\"."));
    }
    for sequence in ["..", "@{", "//"] {
        if text.contains(sequence) {
            return Some(format!("{refused} and it contains \"{sequence}\"."));
        }
    }
    if let Some(first) = text.chars().next().filter(|c| matches!(c, '-' | '/')) {
        return Some(format!("{refused} and it starts with \"{first}\"."));
    }
    if let Some(last) = text.chars().last().filter(|c| matches!(c, '.' | '/')) {
        return Some(format!("{refused} and it ends with \"{last}\"."));
    }
    for part in text.split('/') {
        if part.starts_with('.') {
            return Some(format!(
                "{refused} and its part \"{part}\" starts with \".\"."
            ));
        }
        if part.ends_with(".lock") {
            return Some(format!(
                "{refused} and its part \"{part}\" ends with \".lock\"."
            ));
        }
    }
    if text
        .chars()
        .any(|c| u32::from(c) < 0x20 || u32::from(c) == 0x7f)
    {
        return Some(format!("{refused} and it contains a control character."));
    }
    None
}

/// `referenceRefusal(title, reference)`.
pub(crate) fn reference_refusal(title: &str, reference: Option<&str>) -> Option<String> {
    let problem = reference_problem(reference?)?;
    Some(format!(
        "\"{title}\" names a Reference EO cannot use. {problem}"
    ))
}

/// `proposedReviewers(title, sent)` through `normaliseReviewers` (EO-743): the reviewers as stored,
/// none where none were sent, or the refusal.
pub(crate) fn proposed_reviewers(
    title: &str,
    sent: Option<&Value>,
) -> Result<Option<Value>, String> {
    let Some(sent) = sent else {
        return Ok(None);
    };
    let mut reviewers: Vec<String> = Vec::new();
    for entry in sent.as_array().into_iter().flatten() {
        let handle = crate::ported::js_trim(entry.as_str().unwrap_or_default());
        if handle.is_empty() {
            continue;
        }
        if handle.chars().any(|c| js_whitespace(c) || c == ',') {
            return Err(format!(
                "\"{title}\" names a reviewer EO cannot ask for. \"{handle}\" is not a reviewer EO can ask for: a reviewer is one forge handle — a GitHub login, a GitHub org/team or a GitLab username — with no space or comma in it. Give each reviewer as its own entry."
            ));
        }
        if !reviewers.iter().any(|held| held == handle) {
            reviewers.push(handle.to_owned());
        }
    }
    Ok(Some(json!(reviewers)))
}

/// `resolveDependsOn(db, projectId, entries)`: the items a new item is to wait for, each once with
/// its rule, or why it cannot wait for one.
pub fn resolve_depends_on(store: &Store, project_id: &Value, entries: &[Value]) -> Outcome<Value> {
    let mut found: Vec<(Value, Value)> = Vec::new();
    for entry in entries {
        let (reference, gate) = dependency_on_item(entry);
        let wanted = template(Some(&reference));
        let key = crate::ported::js_trim(&wanted);
        let Some(dependency) = get_item_by_key(store, key)? else {
            return Ok(refusal(format!(
                "There is no ticket {key} for this to depend on."
            )));
        };
        if !same(field(&dependency, "projectId"), Some(project_id)) {
            return Ok(refusal(format!(
                "{} is on a different project.",
                key_of(&dependency)
            )));
        }
        let pipeline = if field(&dependency, "stepId").is_none_or(Value::is_null) {
            Value::Null
        } else {
            field(&dependency, "pipelineId")
                .cloned()
                .unwrap_or(Value::Null)
        };
        let judged = judge_gate(
            store,
            &json!({ "label": key_of(&dependency), "pipelineId": pipeline }),
            &gate,
        )?;
        if field(&judged, "ok") != Some(&Value::Bool(true)) {
            return Ok(judged);
        }
        let judged_gate = field(&judged, "gate").cloned().unwrap_or(Value::Null);
        let id = field(&dependency, "id").cloned().unwrap_or(Value::Null);
        match found.iter_mut().find(|(held, _)| *held == id) {
            Some((_, earlier)) => {
                if field(earlier, "gate") != Some(&judged_gate) {
                    return Ok(refusal(format!(
                        "{} is named twice with two different rules, so it is not clear what this should wait for.",
                        key_of(&dependency)
                    )));
                }
                *earlier = json!({ "item": dependency, "gate": judged_gate });
            }
            None => found.push((id, json!({ "item": dependency, "gate": judged_gate }))),
        }
    }
    let dependencies: Vec<Value> = found.into_iter().map(|(_, edge)| edge).collect();
    let items: Vec<Value> = dependencies
        .iter()
        .map(|edge| field(edge, "item").cloned().unwrap_or(Value::Null))
        .collect();
    Ok(json!({ "ok": true, "items": items, "dependencies": dependencies }))
}

/// `containerFiledAlone(type)`.
pub fn container_filed_alone(label: &str) -> String {
    format!(
        "A {label} holds work rather than being work, so there is nothing to file on its own. Ask for a plan — a {label} with the work under it — or file this as one of the work types."
    )
}

/// `routeToProject(db, projectId, parent, named, fallbackWorkspaceId)`.
fn route_to_project(
    store: &Store,
    project_id: &Value,
    parent: Option<&Value>,
    named: Option<&str>,
    fallback: Option<&str>,
) -> Outcome<Result<Value, String>> {
    if let Some(workspace) = parent
        .and_then(|parent| field(parent, "workspaceId"))
        .filter(|workspace| crate::ported::js::truthy(workspace))
    {
        return Ok(Ok(workspace.clone()));
    }
    let members = project_members(store, project_id)?;
    if members.len() < 2 {
        return Ok(Ok(members
            .first()
            .map_or(Value::Null, |member| json!(member.id))));
    }
    let names = members
        .iter()
        .map(|member| member.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let wanted = named.map(crate::ported::js_trim).unwrap_or_default();
    if wanted.is_empty()
        && let Some(fallback) = fallback
        && members.iter().any(|member| member.id == fallback)
    {
        return Ok(Ok(json!(fallback)));
    }
    if wanted.is_empty() {
        return Ok(Err(format!(
            "This project spans {} repositories ({names}), and the proposal does not say which one this belongs in.",
            members.len()
        )));
    }
    Ok(members
        .iter()
        .find(|member| member.label.to_lowercase() == wanted.to_lowercase())
        .map(|member| json!(member.id))
        .ok_or_else(|| {
            format!("\"{wanted}\" is not a repository on this project. It spans: {names}.")
        }))
}

/// `JiraIssueKeySchema`: trimmed, upper-cased, `^[A-Z][A-Z0-9_]+-\d+$`.
fn jira_issue_key(key: &str) -> Option<String> {
    let canonical = crate::ported::js_trim(key).to_uppercase();
    let (project, number) = canonical.rsplit_once('-')?;
    let mut letters = project.chars();
    let first_ok = letters.next().is_some_and(|c| c.is_ascii_uppercase());
    let rest: Vec<char> = letters.collect();
    let ok = first_ok
        && !rest.is_empty()
        && rest
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit());
    ok.then_some(canonical)
}

/// `resolveSubmittedJiraKey(db, key)`: the key in its canonical spelling, or why not.
fn resolve_submitted_jira_key(store: &Store, key: &str) -> Outcome<Result<String, String>> {
    let Some(canonical) = jira_issue_key(key) else {
        return Ok(Err(format!(
            "\"{}\" is not a Jira issue key. They look like KAN-123.",
            crate::ported::js_trim(key)
        )));
    };
    if let Some(holder) = get_item_by_jira_key(store, &canonical)? {
        return Ok(Err(format!(
            "{} is already linked to {canonical}.",
            key_of(&holder)
        )));
    }
    Ok(Ok(canonical))
}

/// `jiraStateOf(item)`: its key and whether its sync is on.
pub(crate) fn jira_state_of(item: &Value) -> (Option<String>, bool) {
    let data = field(item, "extensions").and_then(|extensions| field(extensions, "jira"));
    let Some(state) = data.and_then(Value::as_object) else {
        return (None, true);
    };
    let nullable_string =
        |key: &str| matches!(state.get(key), None | Some(Value::Null | Value::String(_)));
    let flag = |key: &str| matches!(state.get(key), None | Some(Value::Bool(_)));
    if !(nullable_string("key") && nullable_string("id") && flag("sync") && flag("pullPending")) {
        return (None, true);
    }
    (
        state.get("key").and_then(Value::as_str).map(str::to_owned),
        state.get("sync").and_then(Value::as_bool).unwrap_or(true),
    )
}

fn engine_note(store: &Store, item_id: &Value, body: String) -> Outcome<()> {
    comments::post_comment(
        store,
        &json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }),
    )?;
    Ok(())
}

/// `noteJiraSubmission(db, item)`: what an item's thread says about the Jira it arrived with.
fn note_jira_submission(store: &Store, item: &Value) -> Outcome<()> {
    let id = field(item, "id").cloned().unwrap_or(Value::Null);
    let (key, sync) = jira_state_of(item);
    if let Some(key) = &key {
        engine_note(
            store,
            &id,
            if sync {
                format!(
                    "This ticket mirrors {key}. The issue's comments and attachments are being brought in now, and its summary, description and acceptance criteria replace what this ticket was created with — a note will record whatever they replaced."
                )
            } else {
                format!("This ticket mirrors {key}.")
            },
        )?;
    }
    if !sync {
        engine_note(
            store,
            &id,
            match &key {
                Some(key) => format!(
                    "Jira sync is off, so nothing here reaches {key} and nothing comes back from it. The key stays attached: switching sync on resumes against the same issue."
                ),
                None => {
                    "Jira sync is off, so this ticket will not be pushed to Jira or pulled from it."
                        .to_owned()
                }
            },
        )?;
    }
    Ok(())
}

/// `missingSpecFields(shape, spec)` from the issues `specIssues` found.
pub(crate) fn missing_spec_fields(shape: &Value, issues: &[Value]) -> Outcome<Vec<Value>> {
    let named: Vec<String> = issues
        .iter()
        .map(|issue| {
            template(Some(
                field(issue, "path")
                    .and_then(|path| path.get(0))
                    .unwrap_or(&json!("")),
            ))
        })
        .collect();
    Ok(core_schemas_specshape_rs::port::spec_fields(shape.clone())
        .map_err(thrown)?
        .into_iter()
        .filter(|spec_field| named.contains(&template(field(spec_field, "name"))))
        .collect())
}

/// `applyNewItem(db, projectId, handed, pipelineId, jira)`: one item, complete, on its pipeline's
/// entry step, waiting for what it names; or why not.
pub fn apply_new_item(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    project_id: &Value,
    handed: &Value,
    pipeline_id: Option<&str>,
    jira: &Value,
) -> Outcome<Value> {
    let title = template(field(handed, "title"));
    let reference = named_reference(field(handed, "reference"));
    if let Some(refused) = reference_refusal(&title, reference.as_deref()) {
        return Ok(refusal(refused));
    }
    let reviewers = match proposed_reviewers(&title, field(handed, "reviewers")) {
        Ok(reviewers) => reviewers,
        Err(reason) => return Ok(refusal(reason)),
    };

    let parent = match field(handed, "parent") {
        None => None,
        Some(named) => {
            let named = template(Some(named));
            let Some(parent) = get_item_by_key(store, &named)? else {
                return Ok(refusal(format!(
                    "There is no ticket {named} to put this under."
                )));
            };
            if field(&parent, "container") != Some(&Value::Bool(true)) {
                return Ok(refusal(format!(
                    "{} is a {}, which is not a container, so nothing can be filed under it.",
                    key_of(&parent),
                    template(field(&parent, "type"))
                )));
            }
            if !same(field(&parent, "projectId"), Some(project_id)) {
                return Ok(refusal(format!(
                    "{} is on a different project.",
                    key_of(&parent)
                )));
            }
            Some(parent)
        }
    };

    let depends_on = field(handed, "depends_on")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let waited_for = resolve_depends_on(store, project_id, depends_on)?;
    if field(&waited_for, "ok") != Some(&Value::Bool(true)) {
        return Ok(waited_for);
    }
    let dependencies: Vec<Value> = field(&waited_for, "dependencies")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let item_type = match resolve_type(
        store,
        project_id,
        field(handed, "type").unwrap_or(&Value::Null),
    )? {
        Ok(found) => found,
        Err(problem) => return Ok(refusal(problem)),
    };
    if item_type.container {
        return Ok(refusal(container_filed_alone(&type_label(
            store,
            &item_type.id,
        )?)));
    }
    let spec = field(handed, "spec").cloned().unwrap_or(Value::Null);
    let issues = spec_issues(&item_type.spec_shape, Some(&spec))?;
    if !issues.is_empty() {
        let missing = missing_spec_fields(&item_type.spec_shape, &issues)?;
        let slug = &item_type.slug;
        let reason = match missing.as_slice() {
            [] => format!(
                "A {slug} does not accept this:\n{}",
                format_issues(&issues)?
            ),
            [only] if field(only, "description").is_some() => format!(
                "A {slug} needs {} — {}.",
                template(field(only, "phrase")),
                template(field(only, "description"))
            ),
            _ => format!(
                "A {slug} filed this way reaches the board without going through intake, so it has to arrive complete. Missing: {}.",
                missing
                    .iter()
                    .map(|spec_field| template(field(spec_field, "name")))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        return Ok(refusal(reason));
    }

    let fallback = field(handed, "fallbackWorkspaceId").and_then(Value::as_str);
    let workspace = match route_to_project(
        store,
        project_id,
        parent.as_ref(),
        text(handed, "repository"),
        fallback,
    )? {
        Ok(workspace) => workspace,
        Err(reason) => return Ok(refusal(reason)),
    };

    let placement = resolve_placement(store, project_id, pipeline_id, text(handed, "pipeline"))?;
    if let Some(problem) = field(&placement, "problem") {
        let mut refused = Map::new();
        refused.insert("ok".into(), Value::Bool(false));
        refused.insert("reason".into(), problem.clone());
        if field(&placement, "needsPipeline") == Some(&Value::Bool(true)) {
            refused.insert("needsPipeline".into(), Value::Bool(true));
        }
        return Ok(Value::Object(refused));
    }
    let placement = Placement::of(&placement);

    let base = text(handed, "baseBranch");
    let existing = text(handed, "existingBranch");
    if base.is_some() || existing.is_some() {
        let step = template(Some(&placement.entry_step_id));
        let landing = Landing {
            container: item_type.container,
            workspace_id: workspace.as_str(),
            project_id: project_id.as_str(),
            step_id: &step,
        };
        if let Some(refused) = story_branch_refusal(store, &title, base, existing, &landing)? {
            return Ok(refusal(refused));
        }
    }

    let link = match text(jira, "key") {
        None => None,
        Some(key) => match resolve_submitted_jira_key(store, key)? {
            Ok(canonical) => Some(canonical),
            Err(reason) => return Ok(refusal(reason)),
        },
    };

    let git = story_git_state(base, existing, reference.as_deref(), reviewers.as_ref());
    let mut input = Map::new();
    input.insert(
        "type".into(),
        json!({ "packSlug": item_type.pack_slug, "slug": item_type.slug }),
    );
    input.insert(
        "parentId".into(),
        parent
            .as_ref()
            .and_then(|parent| field(parent, "id"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    input.insert("workspaceId".into(), workspace);
    input.insert("projectId".into(), project_id.clone());
    input.insert(
        "title".into(),
        field(handed, "title").cloned().unwrap_or(Value::Null),
    );
    input.insert(
        "body".into(),
        field(handed, "body").cloned().unwrap_or(Value::Null),
    );
    input.insert("spec".into(), spec);
    if let Some(created_by) = field(handed, "createdBy") {
        input.insert("createdBy".into(), created_by.clone());
    }
    if let Some(priority) = field(handed, "priority") {
        input.insert("priority".into(), priority.clone());
    }
    input.insert("pipelineId".into(), placement.pipeline_id.clone());
    input.insert("stepId".into(), placement.entry_step_id.clone());
    if let Some(key) = &link {
        input.insert("jiraKey".into(), json!(key));
    }
    if let Some(sync) = field(jira, "sync") {
        input.insert("jiraSync".into(), sync.clone());
    }
    if let Some(git) = git {
        input.insert("git".into(), git);
    }
    let item = match create_item(store, &Value::Object(input))? {
        Ok(item) => item,
        Err(problem) => return Ok(refusal(problem)),
    };

    note_jira_submission(store, &item)?;

    for dependency in &dependencies {
        let other = field(dependency, "item").unwrap_or(&Value::Null);
        let gate = field(dependency, "gate").unwrap_or(&Value::Null);
        if let Some(problem) = add_edge(store, &item, other, gate)? {
            return Ok(refusal(problem));
        }
    }

    let warnings = gate_warnings(warn, &item, &dependencies)?;
    post_gate_warnings(store, &item, &warnings)?;
    let mut applied = Map::new();
    applied.insert("ok".into(), Value::Bool(true));
    applied.insert("created".into(), json!([item]));
    applied.insert("changed".into(), json!([]));
    if !warnings.is_empty() {
        applied.insert("warnings".into(), json!(warnings));
    }
    Ok(Value::Object(applied))
}

/// The keys a plan gives: the feature's, and each story's by position.
type PlanKeys = (Option<String>, Vec<Option<String>>);

/// `resolvePlanJiraKeys(db, proposal, jira)`: every key a plan gives, before anything exists — the
/// feature's, then each story's by position — or why one cannot be given.
fn resolve_plan_jira_keys(
    store: &Store,
    stories: &[Value],
    jira: &Value,
) -> Outcome<Result<PlanKeys, String>> {
    let mut claimed: Vec<(String, String)> = Vec::new();
    let mut resolve_one = |key: Option<&str>,
                           label: String|
     -> Outcome<Result<Option<String>, String>> {
        let Some(key) = key else {
            return Ok(Ok(None));
        };
        let canonical = match resolve_submitted_jira_key(store, key)? {
            Ok(canonical) => canonical,
            Err(reason) => return Ok(Err(reason)),
        };
        if let Some((_, holder)) = claimed.iter().find(|(held, _)| *held == canonical) {
            return Ok(Err(format!(
                "This plan gives {canonical} to {holder} and to {label}. One Jira issue is one EO ticket."
            )));
        }
        claimed.push((canonical.clone(), label));
        Ok(Ok(Some(canonical)))
    };
    let feature = match resolve_one(text(jira, "key"), "the feature".to_owned())? {
        Ok(feature) => feature,
        Err(reason) => return Ok(Err(reason)),
    };
    let given = field(jira, "stories").and_then(Value::as_array);
    let mut keys = Vec::with_capacity(stories.len());
    for (index, story) in stories.iter().enumerate() {
        let key = given
            .and_then(|given| given.get(index))
            .and_then(|entry| text(entry, "key"));
        let label = format!("the story \"{}\"", template(field(story, "title")));
        match resolve_one(key, label)? {
            Ok(key) => keys.push(key),
            Err(reason) => return Ok(Err(reason)),
        }
    }
    Ok(Ok((feature, keys)))
}

/// `noteJiraPlan(db, feature, stories)`: on the feature only, what of the plan mirrors Jira and
/// what of it is silent.
fn note_jira_plan(store: &Store, feature: &Value, stories: &[Value]) -> Outcome<()> {
    let mut created = vec![feature.clone()];
    created.extend(stories.iter().cloned());
    let states: Vec<(String, Option<String>, bool)> = created
        .iter()
        .map(|item| {
            let (key, sync) = jira_state_of(item);
            (key_of(item), key, sync)
        })
        .collect();
    let linked: Vec<&(String, Option<String>, bool)> =
        states.iter().filter(|state| state.1.is_some()).collect();
    let silenced: Vec<&(String, Option<String>, bool)> =
        states.iter().filter(|state| !state.2).collect();
    let pulling = linked.iter().filter(|state| state.2).count();
    let total = created.len();
    let feature_id = field(feature, "id").cloned().unwrap_or(Value::Null);
    if !linked.is_empty() {
        let mut body = vec![
            if linked.len() == 1 {
                format!(
                    "1 of the {total} tickets this plan created mirrors an issue that already exists in Jira:"
                )
            } else {
                format!(
                    "{} of the {total} tickets this plan created mirror issues that already exist in Jira:",
                    linked.len()
                )
            },
            String::new(),
        ];
        body.extend(
            linked
                .iter()
                .map(|state| format!("- {} — {}", state.0, state.1.as_deref().unwrap_or_default())),
        );
        if pulling > 0 {
            body.push(String::new());
            body.push(format!(
                "{} being read in from Jira now: the issues' comments and attachments arrive on the tickets, and their summaries, descriptions and acceptance criteria replace what this plan said, with a note on each ticket recording what they replaced.",
                if pulling == linked.len() {
                    "Each of those is"
                } else {
                    "Each of those whose Jira sync is on is"
                }
            ));
        }
        engine_note(store, &feature_id, body.join("\n"))?;
    }
    if !silenced.is_empty() {
        engine_note(
            store,
            &feature_id,
            format!(
                "Jira sync is off for {} of the {total} tickets this plan created: {}. Nothing on them reaches Jira and nothing comes back from it. Any key stays attached, so switching sync on resumes against the same issue.",
                silenced.len(),
                silenced
                    .iter()
                    .map(|state| state.0.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )?;
    }
    Ok(())
}

/// `applyNewFeature(db, projectId, proposal, pipelineId, jira)`: a feature, its pinned
/// understanding and decisions, and its stories, from a plan already agreed; or why not, with
/// nothing created.
pub fn apply_new_feature(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    project_id: &Value,
    proposal: &Value,
    pipeline_id: Option<&str>,
    jira: &Value,
) -> Outcome<Value> {
    let title = template(field(proposal, "title"));
    let reference = named_reference(field(proposal, "reference"));
    if let Some(refused) = reference_refusal(&title, reference.as_deref()) {
        return Ok(refusal(refused));
    }
    let reviewers = match proposed_reviewers(&title, field(proposal, "reviewers")) {
        Ok(reviewers) => reviewers,
        Err(reason) => return Ok(refusal(reason)),
    };

    let stories: Vec<Value> = field(proposal, "stories")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let children =
        core_schemas_refine_rs::port::children_from_stories(stories.clone()).map_err(thrown)?;
    if let Err(reason) = build_proposal(store, project_id, &children)? {
        return Ok(refusal(reason));
    }

    let placement = resolve_placement(store, project_id, pipeline_id, text(proposal, "pipeline"))?;
    if let Some(problem) = field(&placement, "problem") {
        let mut refused = Map::new();
        refused.insert("ok".into(), Value::Bool(false));
        refused.insert("reason".into(), problem.clone());
        if field(&placement, "needsPipeline") == Some(&Value::Bool(true)) {
            refused.insert("needsPipeline".into(), Value::Bool(true));
        }
        return Ok(Value::Object(refused));
    }
    let placement = Placement::of(&placement);

    let (feature_key, story_keys) = match resolve_plan_jira_keys(store, &stories, jira)? {
        Ok(keys) => keys,
        Err(reason) => return Ok(refusal(reason)),
    };

    // `createPlan`, its refusals asked before its first write.
    let mut input = Map::new();
    input.insert(
        "type".into(),
        json!({ "packSlug": "developer", "slug": "feature" }),
    );
    input.insert(
        "title".into(),
        field(proposal, "title").cloned().unwrap_or(Value::Null),
    );
    input.insert("pipelineId".into(), Value::Null);
    input.insert("stepId".into(), Value::Null);
    input.insert("projectId".into(), project_id.clone());
    if let Some(priority) = field(proposal, "priority") {
        input.insert("priority".into(), priority.clone());
    }
    if let Some(key) = &feature_key {
        input.insert("jiraKey".into(), json!(key));
    }
    if let Some(sync) = field(jira, "sync") {
        input.insert("jiraSync".into(), sync.clone());
    }
    if reference.is_some() || reviewers.is_some() {
        let mut git = Map::new();
        if let Some(reference) = &reference {
            git.insert("reference".into(), json!(reference));
        }
        if let Some(reviewers) = &reviewers {
            git.insert("reviewers".into(), reviewers.clone());
        }
        input.insert("git".into(), Value::Object(git));
    }
    let input = Value::Object(input);
    let judged = match judge_creation(store, &input)? {
        Ok(judged) => judged,
        Err(problem) => return Ok(refusal(problem)),
    };
    let links: Vec<Value> = story_keys
        .iter()
        .enumerate()
        .map(|(index, key)| {
            let mut link = Map::new();
            link.insert(
                "key".into(),
                key.as_ref().map_or(Value::Null, |key| json!(key)),
            );
            let sync = field(jira, "stories")
                .and_then(|given| given.get(index))
                .and_then(|entry| field(entry, "sync"));
            if let Some(sync) = sync {
                link.insert("sync".into(), sync.clone());
            }
            Value::Object(link)
        })
        .collect();
    // The feature as its stories are judged against it: on the project, in no repository.
    let as_it_will_be = json!({ "id": null, "projectId": project_id, "workspaceId": null });
    let prepared = match prepare(store, &as_it_will_be, &children, &placement, &links)? {
        Ok(prepared) => prepared,
        Err(reason) => return Ok(refusal(reason)),
    };

    let (ids, ()) =
        super::item_create::write_items(store, std::slice::from_ref(&judged), |_, _| Ok(()))?;
    let feature_id = ids.first().cloned().unwrap_or_default();
    let feature = super::reads::get_item(store, &feature_id)?
        .ok_or_else(|| thrown(format!("createItem: item {feature_id} vanished")))?;
    comments::post_comment(
        store,
        &json!({
            "itemId": feature_id,
            "author": { "type": "engine" },
            "kind": "note",
            "pinned": true,
            "body": field(proposal, "understanding").cloned().unwrap_or(Value::Null),
        }),
    )?;
    for settled in field(proposal, "decisions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        comments::post_comment(
            store,
            &json!({
                "itemId": feature_id,
                "author": { "type": "engine" },
                "kind": "decision",
                "pinned": true,
                "body": format!("**{}** — {}", template(field(settled, "topic")), template(field(settled, "decision"))),
            }),
        )?;
    }
    let applied = write(store, warn, &feature, prepared)?;
    let stories: Vec<Value> = field(&applied, "stories")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    note_jira_plan(store, &feature, &stories)?;
    let warnings: Vec<Value> = field(&applied, "warnings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut created = vec![feature];
    created.extend(stories);
    let mut result = Map::new();
    result.insert("ok".into(), Value::Bool(true));
    result.insert("created".into(), Value::Array(created));
    result.insert("changed".into(), json!([]));
    if !warnings.is_empty() {
        result.insert("warnings".into(), Value::Array(warnings));
    }
    Ok(Value::Object(result))
}
