//! An approved plan's stories created (`applyApprovedProposal`, `roles/refine.ts`, R-04, KAN-147,
//! EO-364, EO-365, EO-610, EO-777, EO-780).
//!
//! Until a person approves, a plan is a comment; approving it creates every story under the
//! feature on the pipeline's entry step, with the plan's dependencies and those its overlapping
//! `touches` imply. The plan is refused whole, naming the story, before any row exists — a story
//! that cannot be placed in a repository, a type the project does not have, a spec its type
//! refuses, a branch where no branch is cut, a rule its pipeline cannot hold, or entry rules that
//! keep it out — and a refusal is the caller's to say in the thread (invariant 8). Then the
//! stories and their edges are one transaction (an edge that would close a loop throws and takes
//! every story back), and each story whose `reached` rule is worth a second look says so on its
//! own thread.

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Store};

use super::dependency_change::{
    ReachedGateWarning, add_dependency, gate_warnings, post_gate_warnings,
};
use super::item_create::{
    Judged, Landing, creation_refusal, item_on, project_members, resolve_type,
    story_branch_refusal, story_git_state, write_items,
};
use super::item_dependencies::judge_gate;
use super::refine::{IndexEdge, merge_refine_edges};
use super::spec_issues::{format_issues, spec_issues};
use super::{field, template, text, thrown};

/// `typeOf(child)`: the type a plan states, as a bare slug or `{ packSlug, slug }`; the developer
/// pack's story where it states none.
pub(crate) fn type_of(child: &Value) -> Value {
    match field(child, "type") {
        None | Some(Value::Null) => json!({ "packSlug": "developer", "slug": "story" }),
        Some(stated) => stated.clone(),
    }
}

/// `dependencyOnStory(entry)`: a sibling's index and the rule asked for.
fn dependency_on_story(entry: &Value) -> (Value, Value) {
    match entry {
        Value::Number(_) => (entry.clone(), json!({ "wait": "finished", "step": null })),
        _ => (
            field(entry, "story").cloned().unwrap_or(Value::Null),
            json!({
                "wait": field(entry, "wait").cloned().unwrap_or(Value::Null),
                "step": field(entry, "step").filter(|step| !step.is_null()).cloned().unwrap_or(Value::Null),
            }),
        ),
    }
}

/// `placement`: the pipeline the stories land on and its entry step.
pub struct Placement {
    pub pipeline_id: Value,
    pub entry_step_id: Value,
}

impl Placement {
    pub fn of(value: &Value) -> Self {
        Self {
            pipeline_id: field(value, "pipelineId").cloned().unwrap_or(Value::Null),
            entry_step_id: field(value, "entryStepId").cloned().unwrap_or(Value::Null),
        }
    }
}

/// A plan judged and ready to write.
pub struct Prepared {
    stories: Vec<Judged>,
    edges: Vec<IndexEdge>,
    gates: Vec<Value>,
    derived_count: usize,
}

/// `routeChild(child, feature, members)`.
fn route_child(
    child: &Value,
    feature: &Value,
    members: &[super::item_create::Member],
) -> Result<Value, String> {
    if let [only] = members {
        return Ok(json!(only.id));
    }
    if members.is_empty() {
        return Ok(field(feature, "workspaceId")
            .cloned()
            .unwrap_or(Value::Null));
    }
    let title = template(field(child, "title"));
    let names = members
        .iter()
        .map(|member| member.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let named = text(child, "repository")
        .map(crate::ported::js_trim)
        .unwrap_or_default();
    if named.is_empty() {
        return Err(format!(
            "The story \"{title}\" does not say which repository it belongs to, and this project spans {}: {names}.",
            members.len()
        ));
    }
    members
        .iter()
        .find(|member| member.label.to_lowercase() == named.to_lowercase())
        .map(|member| json!(member.id))
        .ok_or_else(|| {
            format!(
                "The story \"{title}\" names the repository \"{named}\", which is not on this project. It spans: {names}."
            )
        })
}

/// Everything `applyApprovedProposal` asks before its transaction, in its order: the plan's
/// refusal, or the stories to write. `feature` is read for its id, project and repository.
pub fn prepare(
    store: &Store,
    feature: &Value,
    children: &[Value],
    placement: &Placement,
    jira: &[Value],
) -> Outcome<Result<Prepared, String>> {
    let (edges, derived_count) = merge_refine_edges(children)?;
    let project = field(feature, "projectId").cloned().unwrap_or(Value::Null);
    let members = project_members(store, &project)?;
    let mut routed = Vec::with_capacity(children.len());
    for child in children {
        routed.push(route_child(child, feature, &members));
    }
    let mut workspaces = Vec::with_capacity(children.len());
    for route in routed {
        match route {
            Ok(workspace) => workspaces.push(workspace),
            Err(problem) => return Ok(Err(problem)),
        }
    }

    let mut types = Vec::with_capacity(children.len());
    for child in children {
        match resolve_type(store, &project, &type_of(child))? {
            Ok(found) => types.push(found),
            Err(problem) => return Ok(Err(problem)),
        }
    }

    let mut specs = Vec::with_capacity(children.len());
    for (child, item_type) in children.iter().zip(&types) {
        let mut spec = Map::new();
        let touches = field(child, "touches").cloned().unwrap_or(Value::Null);
        if touches
            .as_array()
            .is_some_and(|touches| !touches.is_empty())
        {
            spec.insert("touches".into(), touches);
        }
        let own =
            core_schemas_refine_rs::port::child_spec(item_type.spec_shape.clone(), child.clone())
                .and_then(|own| {
                    core_schemas_specshape_rs::port::with_shape_defaults(
                        item_type.spec_shape.clone(),
                        own,
                    )
                })
                .map_err(thrown)?;
        if let Value::Object(own) = own {
            for (key, value) in own {
                spec.insert(key, value);
            }
        }
        specs.push(Value::Object(spec));
    }
    for ((child, item_type), spec) in children.iter().zip(&types).zip(&specs) {
        let issues = spec_issues(&item_type.spec_shape, Some(spec))?;
        if !issues.is_empty() {
            return Ok(Err(format!(
                "\"{}\" is not a {} this project would accept:\n{}",
                template(field(child, "title")),
                item_type.slug,
                format_issues(&issues)?
            )));
        }
    }

    let step = template(Some(&placement.entry_step_id));
    for ((child, item_type), workspace) in children.iter().zip(&types).zip(&workspaces) {
        let base = text(child, "baseBranch");
        let existing = text(child, "existingBranch");
        if base.is_none() && existing.is_none() {
            continue;
        }
        let landing = Landing {
            container: item_type.container,
            workspace_id: workspace.as_str(),
            project_id: project.as_str(),
            step_id: &step,
        };
        if let Some(refused) = story_branch_refusal(
            store,
            &template(field(child, "title")),
            base,
            existing,
            &landing,
        )? {
            return Ok(Err(refused));
        }
    }

    let mut asked: Vec<(String, Value)> = Vec::new();
    for (from, child) in children.iter().enumerate() {
        for entry in field(child, "depends_on")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (to, gate) = dependency_on_story(entry);
            let sibling = to
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| children.get(index))
                .and_then(|sibling| field(sibling, "title"))
                .map_or_else(|| "?".to_owned(), |title| template(Some(title)));
            let label = format!("\"{sibling}\" (story {} of the plan)", template(Some(&to)));
            let judged = judge_gate(
                store,
                &json!({ "label": label, "pipelineId": placement.pipeline_id }),
                &gate,
            )?;
            let title = template(field(child, "title"));
            if field(&judged, "ok") != Some(&Value::Bool(true)) {
                return Ok(Err(format!(
                    "\"{title}\" cannot wait as it asks. {}",
                    template(field(&judged, "reason"))
                )));
            }
            let judged_gate = field(&judged, "gate").cloned().unwrap_or(Value::Null);
            let key = format!("{from}->{}", template(Some(&to)));
            match asked.iter_mut().find(|(held, _)| *held == key) {
                Some((_, earlier)) => {
                    if *earlier != judged_gate {
                        return Ok(Err(format!(
                            "\"{title}\" names {label} twice with two different rules, so it is not clear what it should wait for."
                        )));
                    }
                    *earlier = judged_gate;
                }
                None => asked.push((key, judged_gate)),
            }
        }
    }
    let gates: Vec<Value> = edges
        .iter()
        .map(|edge| {
            let key = format!("{}->{}", edge.from, template(Some(&edge.to)));
            asked
                .iter()
                .find(|(held, _)| *held == key)
                .map_or_else(|| json!({ "wait": "finished" }), |(_, gate)| gate.clone())
        })
        .collect();

    let mut stories = Vec::with_capacity(children.len());
    for (index, ((child, item_type), workspace)) in
        children.iter().zip(types).zip(&workspaces).enumerate()
    {
        let link = jira.get(index).cloned().unwrap_or(Value::Null);
        let mut input = Map::new();
        input.insert("type".into(), type_of(child));
        input.insert(
            "parentId".into(),
            field(feature, "id").cloned().unwrap_or(Value::Null),
        );
        input.insert("workspaceId".into(), workspace.clone());
        input.insert("projectId".into(), project.clone());
        input.insert(
            "title".into(),
            field(child, "title").cloned().unwrap_or(Value::Null),
        );
        input.insert(
            "body".into(),
            field(child, "body").cloned().unwrap_or(Value::Null),
        );
        input.insert("spec".into(), specs[index].clone());
        if let Some(priority) = field(child, "priority") {
            input.insert("priority".into(), priority.clone());
        }
        input.insert("pipelineId".into(), placement.pipeline_id.clone());
        input.insert("stepId".into(), placement.entry_step_id.clone());
        if let Some(key) = field(&link, "key").filter(|key| !key.is_null()) {
            input.insert("jiraKey".into(), key.clone());
        }
        if let Some(sync) = field(&link, "sync") {
            input.insert("jiraSync".into(), sync.clone());
        }
        if let Some(git) = story_git_state(
            text(child, "baseBranch"),
            text(child, "existingBranch"),
            None,
            None,
        ) {
            input.insert("git".into(), git);
        }
        let input = Value::Object(input);
        if let Some(refused) = creation_refusal(store, &input, &item_type)? {
            return Ok(Err(format!(
                "\"{}\" cannot enter. {refused}",
                template(field(child, "title"))
            )));
        }
        stories.push(Judged { input, item_type });
    }
    Ok(Ok(Prepared {
        stories,
        edges,
        gates,
        derived_count,
    }))
}

/// The writing half: every story and edge in one transaction, then each story's gate warnings on
/// its own thread. `parent` is the feature the stories are filed under.
pub fn write(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    parent: &Value,
    mut prepared: Prepared,
) -> Outcome<Value> {
    for story in &mut prepared.stories {
        if let Value::Object(input) = &mut story.input {
            input.insert(
                "parentId".into(),
                field(parent, "id").cloned().unwrap_or(Value::Null),
            );
        }
    }
    let edges = &prepared.edges;
    let gates = &prepared.gates;
    let (_, stories) = write_items(store, &prepared.stories, |transaction, ids| {
        let id_at = |index: &Value| -> Value {
            index
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| ids.get(index))
                .map_or(Value::Null, |id| json!(id))
        };
        for (edge, gate) in edges.iter().zip(gates) {
            add_dependency(transaction, &json!(ids[edge.from]), &id_at(&edge.to), gate)?;
        }
        let mut stories = Vec::with_capacity(ids.len());
        for id in ids {
            stories.push(item_on(transaction, id)?.unwrap_or(Value::Null));
        }
        Ok(stories)
    })?;
    let mut warnings = Vec::new();
    for (from, story) in stories.iter().enumerate() {
        let own_edges: Vec<Value> = edges
            .iter()
            .zip(gates)
            .filter(|(edge, _)| edge.from == from)
            .map(|(edge, gate)| {
                let to = edge
                    .to
                    .as_u64()
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| stories.get(index))
                    .cloned()
                    .unwrap_or(Value::Null);
                json!({ "item": to, "gate": gate })
            })
            .collect();
        let own = gate_warnings(warn, story, &own_edges)?;
        post_gate_warnings(store, story, &own)?;
        warnings.extend(own);
    }
    Ok(json!({
        "ok": true,
        "stories": stories,
        "derivedEdgeCount": prepared.derived_count,
        "warnings": warnings,
    }))
}

/// `applyApprovedProposal(db, feature, children, placement, jira)`: `{ ok: true, stories,
/// derivedEdgeCount, warnings }`, or `{ ok: false, reason }` with nothing created.
pub fn apply_approved_proposal(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    feature: &Value,
    children: &[Value],
    placement: &Placement,
    jira: &[Value],
) -> Outcome<Value> {
    match prepare(store, feature, children, placement, jira)? {
        Err(reason) => Ok(json!({ "ok": false, "reason": reason })),
        Ok(prepared) => write(store, warn, feature, prepared),
    }
}
