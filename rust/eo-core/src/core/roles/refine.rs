//! A refine run's plan, read and rendered for a person to approve (`roles/refine.ts`, KAN-19): the
//! children's own dependencies merged with those their overlapping `touches` imply, refused where
//! a branch it names is one git would not take or where the merge makes a cycle, and otherwise
//! written out ticket by ticket.
//!
//! `applyApprovedProposal` (the approval's write: items created, dependencies added, gate
//! warnings posted) is not here: it is the IPC handler's, with `itemDependencies.ts`'s gate
//! judgement it shares.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store};

use super::intake::resolve_item_type;
use super::{field, number, template, text, thrown};

/// `IndexEdge`: story `from` depends on story `to`, waiting as `gate` says.
#[derive(Debug, Clone)]
pub struct IndexEdge {
    pub from: usize,
    pub to: Value,
    pub gate: Value,
}

/// `dependencyOnStory(entry)` (`@eo/core`'s `dependencyGates.ts`).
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

/// `mergeRefineEdges(children)`: the stated edges, then those derived from `touches`, each pair
/// once, and how many were derived.
pub fn merge_refine_edges(children: &[Value]) -> Outcome<(Vec<IndexEdge>, usize)> {
    let mut seen: Vec<String> = Vec::new();
    let mut edges = Vec::new();
    let mut add = |edge: IndexEdge| -> bool {
        let key = format!("{}->{}", edge.from, template(Some(&edge.to)));
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
        edges.push(edge);
        true
    };
    for (index, child) in children.iter().enumerate() {
        for entry in field(child, "depends_on")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (story, gate) = dependency_on_story(entry);
            add(IndexEdge {
                from: index,
                to: story,
                gate,
            });
        }
    }
    let stories: Vec<Value> = children
        .iter()
        .map(|child| json!({ "touches": field(child, "touches").cloned().unwrap_or(Value::Null) }))
        .collect();
    let derived = dag_rs::port::derive_deps_from_touches(Value::Array(stories)).map_err(thrown)?;
    let mut derived_count = 0;
    for derived in derived.as_array().into_iter().flatten() {
        let from = field(derived, "storyIndex")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let to = field(derived, "dependsOnIndex")
            .cloned()
            .unwrap_or(Value::Null);
        let edge = IndexEdge {
            from: usize::try_from(from).unwrap_or_default(),
            to,
            gate: json!({ "wait": "finished", "step": null }),
        };
        if add(edge) {
            derived_count += 1;
        }
    }
    Ok((edges, derived_count))
}

/// `typeOf(child)`: the child's type — its slug, and the pack where it is a qualified one — the
/// developer pack's story where it names none.
fn type_of(child: &Value) -> (String, Option<String>) {
    match field(child, "type") {
        None | Some(Value::Null) => ("story".to_owned(), Some("developer".to_owned())),
        Some(Value::String(slug)) => (slug.clone(), None),
        Some(other) => (
            template(field(other, "slug")),
            Some(template(field(other, "packSlug"))),
        ),
    }
}

/// `specLines(db, projectId, child)`: the child's spec, field by field, as its type labels them.
fn spec_lines(store: &Store, project_id: &Value, child: &Value) -> Outcome<Vec<String>> {
    let (slug, pack) = type_of(child);
    let Ok(found) = resolve_item_type(store, project_id, &slug, pack.as_deref())? else {
        return Ok(Vec::new());
    };
    let spec = field(child, "spec").cloned().unwrap_or(Value::Null);
    let mut lines = Vec::new();
    for spec_field in
        core_schemas_specshape_rs::port::spec_fields(found.spec_shape).map_err(thrown)?
    {
        let value = field(&spec, &template(field(&spec_field, "name")));
        let label = template(field(&spec_field, "label"));
        if text(&spec_field, "kind") == Some("string list") {
            let entries: Vec<&str> = match value {
                Some(Value::Array(entries)) => entries
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|entry| !crate::ported::js_trim(entry).is_empty())
                    .collect(),
                _ => Vec::new(),
            };
            if !entries.is_empty() {
                lines.push(String::new());
                lines.extend(entries.iter().map(|entry| format!("- {entry}")));
            }
            continue;
        }
        match value {
            Some(Value::String(said)) if !crate::ported::js_trim(said).is_empty() => {
                lines.push(String::new());
                lines.push(format!("**{label}:** {}", crate::ported::js_trim(said)));
            }
            Some(value @ (Value::Number(_) | Value::Bool(_))) => {
                lines.push(String::new());
                lines.push(format!("**{label}:** {}", template(Some(value))));
            }
            _ => {}
        }
    }
    Ok(lines)
}

/// `baseBranchLine(baseBranch)`.
pub fn base_branch_line(base_branch: &str) -> String {
    format!("_Branches from `{base_branch}`, and its pull request opens against it._")
}

/// `existingBranchLine(branch)`.
pub fn existing_branch_line(branch: &str) -> String {
    format!(
        "_Works on the existing branch `{branch}`, keeping every commit already on it, and its pull request opens from it._"
    )
}

/// `renderProposal(db, projectId, children, edges, derivedEdgeCount)`.
pub fn render_proposal(
    store: &Store,
    project_id: &Value,
    children: &[Value],
    edges: &[IndexEdge],
    derived_count: usize,
) -> Outcome<String> {
    let count = children.len();
    let mut lines = vec![
        format!(
            "Here is how I would break this down, into {count} {}:",
            if count == 1 { "ticket" } else { "tickets" }
        ),
        String::new(),
    ];
    for (index, child) in children.iter().enumerate() {
        lines.push(format!(
            "**{}. {}**",
            index + 1,
            template(field(child, "title"))
        ));
        lines.push(String::new());
        lines.push(template(field(child, "body")));
        lines.extend(spec_lines(store, project_id, child)?);
        let depends_on: Vec<String> = edges
            .iter()
            .filter(|edge| edge.from == index)
            .map(|edge| {
                let to = edge
                    .to
                    .as_f64()
                    .map_or_else(|| "NaN".to_owned(), |to| number(to + 1.0));
                let suffix = match text(&edge.gate, "wait") {
                    Some("none") => " (without waiting for it)".to_owned(),
                    Some("reached") => format!(
                        " (until it reaches {})",
                        field(&edge.gate, "step")
                            .filter(|step| !step.is_null())
                            .map_or_else(|| "a step".to_owned(), |step| template(Some(step)))
                    ),
                    _ => String::new(),
                };
                format!("#{to}{suffix}")
            })
            .collect();
        if !depends_on.is_empty() {
            lines.push(String::new());
            lines.push(format!("_Depends on {}._", depends_on.join(", ")));
        }
        if let Some(base) = field(child, "baseBranch") {
            lines.push(String::new());
            lines.push(base_branch_line(&template(Some(base))));
        }
        if let Some(existing) = field(child, "existingBranch") {
            lines.push(String::new());
            lines.push(existing_branch_line(&template(Some(existing))));
        }
        lines.push(String::new());
    }
    if derived_count > 0 {
        lines.push(format!(
            "{derived_count} dependenc{} inferred from tickets touching the same files.",
            if derived_count == 1 {
                "y was"
            } else {
                "ies were"
            }
        ));
        lines.push(String::new());
    }
    lines.push("Approve to create these as tickets, or reply saying what to change.".to_owned());
    Ok(lines.join("\n"))
}

/// `buildProposal(db, projectId, children)`: the proposal's body, or why there is none.
pub fn build_proposal(
    store: &Store,
    project_id: &Value,
    children: &[Value],
) -> Outcome<Result<String, String>> {
    for child in children {
        let title = template(field(child, "title"));
        if let Some(base) = field(child, "baseBranch")
            && let Some(problem) =
                crate::core::jobs::branch::branch_name_problem(&template(Some(base)))
        {
            return Ok(Err(format!(
                "\"{title}\" names a base branch EO cannot use. {problem}"
            )));
        }
        if let Some(existing) = field(child, "existingBranch")
            && let Some(problem) =
                crate::core::jobs::branch::branch_name_problem(&template(Some(existing)))
        {
            return Ok(Err(format!(
                "\"{title}\" names an existing branch EO cannot use. {problem}"
            )));
        }
    }
    let (edges, derived_count) = merge_refine_edges(children)?;
    let pairs: Vec<Value> = edges
        .iter()
        .map(|edge| json!({ "itemId": edge.from.to_string(), "dependsOnId": template(Some(&edge.to)) }))
        .collect();
    let cycle = dag_rs::port::detect_cycle(Value::Array(pairs)).map_err(thrown)?;
    if let Value::Array(cycle) = cycle {
        let readable: Vec<Value> = cycle
            .iter()
            .map(|id| {
                let id = template(Some(id));
                let title = id
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| children.get(index))
                    .and_then(|child| field(child, "title"))
                    .map_or_else(|| "?".to_owned(), |title| template(Some(title)));
                Value::String(format!("children[{id}] (\"{title}\")"))
            })
            .collect();
        let path = dag_rs::port::format_cycle_path(Value::Array(readable)).map_err(thrown)?;
        return Ok(Err(format!(
            "Merging the proposed dependencies with those derived from overlapping `touches` produces a cycle: {}. There is nothing to approve — reply with how to break the loop and I will redo the plan.",
            template(Some(&path))
        )));
    }
    Ok(Ok(render_proposal(
        store,
        project_id,
        children,
        &edges,
        derived_count,
    )?))
}
