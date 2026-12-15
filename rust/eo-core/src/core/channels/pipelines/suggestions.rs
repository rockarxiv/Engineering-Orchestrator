//! A suggested change to a pipeline the organisation manages (EO-331, ARCHITECTURE.md,
//! "Divergence and suggestions"): `ipc/suggestionCommands.ts`'s reads of a suggestion, what
//! approving one does, and the divergence line.
//!
//! - [`refusal`] — `suggestionDoors(db).refusal` (`suggestionRefusal`): why approving this item
//!   cannot publish its document, asked before anything of the decision is written.
//! - [`settle`] — `suggestionDoors(db).settle` (`settleSuggestion`): the document applied to the
//!   pipeline (`applyDocument`, merged over the rows that are here, through
//!   `replacePipelineGraph`), the pipelines section published for it
//!   (`publishSectionCommand`, [`super::sections::publish`]), and EO's note on the thread saying
//!   which happened, addressed to the author (`suggestionMentions`). A document that cannot be
//!   applied any more (the race the refusal guards) is said as EO's note too (invariant 8).
//! - [`divergence`] — `pipelines:divergence` (`divergenceCommand`).
//! - [`detail`] — `suggestions:detail` (`suggestionDetailCommand`, W8 LB-2): the document against
//!   what is published (`suggestionDiff` over `diffVersions`, the document's kinds bound as
//!   approving it would bind them), the needs its author saw (the caller's, which holds the
//!   machine), the modules nobody here approved, its author and why approving it would refuse.
//!
//! Approving a suggestion is `items:decide` (invariant 1: only the transition moves the item);
//! the core's decide asks these two as `call pack.suggestions.*` at the points the TypeScript
//! asks them, and the core's own pack answers them here ([`answer`]), so nothing waits on Node
//! between the person's comment and the transition (rust/W8.md C4a). The graph written is data
//! (invariant 7): steps and routes as the document carries them, the rows' own fields kept.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::boot::templates::export::parse_export;
use crate::core::boot::templates::graph::{GraphOptions, replace_pipeline_graph};
use crate::core::boot::templates::judge::projects_served_by_pipeline;
use crate::core::channels::checks::Acting;
use crate::core::channels::identity::people::acting_caller;
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::{get_pipeline, list_steps_for_pipeline};
use crate::core::roles::template;
use crate::core::store::sql::{all, bound, first, json_column, text};
use crate::core::store::{Outcome, Store, Thrown, comments, refuse};

/// `SUGGESTION_PACK_SLUG`, `SUGGESTION_ITEM_TYPE_SLUG` and `SUGGESTION_APPROVED`
/// (`packages/core/src/suggestions.ts`).
const SUGGESTION_PACK_SLUG: &str = "eo";
const SUGGESTION_ITEM_TYPE_SLUG: &str = "pipeline_change";
const SUGGESTION_APPROVED: &str = "approved";

/// `suggestionRefusal`'s sentence for a suggestion whose document EO cannot read.
const NO_DOCUMENT: &str = "This suggestion carries no document EO can read, so there is nothing to publish. Ask its author to suggest the change again.";

/// `applyProblem`'s sentence for a pipeline that has gone.
const PIPELINE_GONE: &str = "The pipeline this changes is not on this server any more, so there is nothing to publish it to.";

/// `MODULE_ENTRY_RULE_KIND`.
const MODULE: &str = "module";

/// What `getItem` gives this file: the fields a suggestion is read from.
struct ItemRow {
    type_id: Option<String>,
    spec: Value,
    created_by: Value,
}

/// `SuggestionSpec`.
struct Spec {
    pipeline_id: String,
    pipeline_name: String,
    /// `basedOn`: a number, or `null`.
    based_on: Value,
}

/// `suggestionOf(db, itemId)`'s answer.
struct Found {
    item: ItemRow,
    spec: Spec,
    document: Value,
}

/// `getItem(db, itemId)`, as far as this reads it.
fn get_item(connection: &Connection, item_id: &str) -> rusqlite::Result<Option<ItemRow>> {
    first(
        connection,
        "SELECT type_id, spec, created_by FROM items WHERE items.id = ?1",
        &[bound(item_id)],
    )?
    .map(|row| {
        Ok(ItemRow {
            type_id: text(&row[0]),
            spec: json_column(&row[1], "items.spec")?,
            created_by: crate::core::store::sql::js(&row[2]),
        })
    })
    .transpose()
}

/// `getItemForSuggestion(db, itemId) !== null`: the item's type is the record's suggestion type.
fn is_suggestion_type(connection: &Connection, item: &ItemRow) -> rusqlite::Result<bool> {
    let Some(type_id) = &item.type_id else {
        return Ok(false);
    };
    Ok(first(
        connection,
        "SELECT pack_slug, slug FROM item_types WHERE item_types.id = ?1",
        &[bound(type_id)],
    )?
    .is_some_and(|row| {
        text(&row[0]).as_deref() == Some(SUGGESTION_PACK_SLUG)
            && text(&row[1]).as_deref() == Some(SUGGESTION_ITEM_TYPE_SLUG)
    }))
}

/// `specOf(item)`.
fn spec_of(item: &ItemRow) -> Option<Spec> {
    let spec = item.spec.as_object()?;
    let Some(Value::String(pipeline_id)) = spec.get("pipelineId") else {
        return None;
    };
    let pipeline_name = match spec.get("pipelineName") {
        Some(Value::String(name)) => name.clone(),
        _ => pipeline_id.clone(),
    };
    let based_on = match spec.get("basedOn") {
        Some(number @ Value::Number(_)) => number.clone(),
        _ => Value::Null,
    };
    Some(Spec {
        pipeline_id: pipeline_id.clone(),
        pipeline_name,
        based_on,
    })
}

/// `parseExport(currentOutputOf(db, itemId).body)`'s document, or `None` where there is no
/// output or it does not parse.
fn current_document(connection: &Connection, item_id: &str) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT comments.body FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id \
         WHERE (comments.item_id = ?1 AND comments.kind = 'output') ORDER BY comments.created_at DESC, comments.id DESC LIMIT 1",
        &[bound(item_id)],
    )?
    else {
        return Ok(None);
    };
    let Some(body) = text(&row[0]) else {
        return Ok(None);
    };
    let Ok(raw) = serde_json::from_str::<Value>(&body) else {
        return Ok(None);
    };
    Ok(parse_export(&raw).ok())
}

/// The item and whether it is a suggestion; then `suggestionOf(db, itemId)`.
fn read(store: &Store, item_id: &str) -> Outcome<Option<(bool, Option<Found>)>> {
    store.read(|connection| {
        let Some(item) = get_item(connection, item_id)? else {
            return Ok(None);
        };
        if !is_suggestion_type(connection, &item)? {
            return Ok(Some((false, None)));
        }
        let Some(spec) = spec_of(&item) else {
            return Ok(Some((true, None)));
        };
        let Some(document) = current_document(connection, item_id)? else {
            return Ok(Some((true, None)));
        };
        Ok(Some((
            true,
            Some(Found {
                item,
                spec,
                document,
            }),
        )))
    })
}

/// `suggestionDoors(db).refusal(itemId, resultKey)`: `suggestionRefusal`, or `null` for an item
/// that is not there.
pub fn refusal(store: &Store, item_id: &str, result_key: &str) -> Outcome<Value> {
    if result_key != SUGGESTION_APPROVED {
        return Ok(Value::Null);
    }
    let Some((suggestion, found)) = read(store, item_id)? else {
        return Ok(Value::Null);
    };
    let Some(found) = found else {
        return Ok(if suggestion {
            Value::String(NO_DOCUMENT.to_owned())
        } else {
            Value::Null
        });
    };
    Ok(
        apply_problem(store, &found.spec.pipeline_id, &found.document)?
            .map_or(Value::Null, Value::String),
    )
}

/// `suggestionDoors(db).settle(itemId, resultKey)` with no device stamped (the core never stamps
/// one): `settleSuggestion` acting as the local person.
pub fn settle(store: &Store, item_id: &str, result_key: &str) -> Outcome<()> {
    if result_key != SUGGESTION_APPROVED {
        return Ok(());
    }
    let Some((_, Some(found))) = read(store, item_id)? else {
        return Ok(());
    };
    let person = store
        .read(|connection| acting_caller(connection, &Acting::Absent))?
        .person;
    let person_id = person
        .as_ref()
        .and_then(|person| person.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let version = match apply_document(
        store,
        &found.spec.pipeline_id,
        &found.document,
        person_id.as_deref(),
    )? {
        Ok(version) => version,
        Err(problem) => {
            comments::post_comment(
                store,
                &json!({ "itemId": item_id, "author": { "type": "engine" }, "body": problem }),
            )?;
            return Ok(());
        }
    };

    let published = super::sections::publish(
        store,
        &super::sections::Publish {
            section: "pipelines".to_owned(),
            pipeline_id: Some(found.spec.pipeline_id.clone()),
            version_number: None,
            acting: Acting::Absent,
        },
    )?;
    // The pipelines section is never handed back.
    let published = match published {
        super::sections::Published::Answer(answer) => answer,
        super::sections::Published::HandBack => Value::Null,
    };
    let name = &found.spec.pipeline_name;
    let version = template(Some(&version));
    let body = match published.get("problem") {
        Some(Value::String(problem)) => {
            format!("Applied as v{version} of \"{name}\", and not published: {problem}")
        }
        _ => format!(
            "Published as v{version} of \"{name}\". Every signed-in desktop takes it on its next sync."
        ),
    };
    // `suggestionMentions`: the author, unless that is the person deciding.
    let mentions = match &found.item.created_by {
        Value::String(author) if Some(author.as_str()) != person_id.as_deref() => {
            vec![json!({ "type": "human", "personId": author })]
        }
        _ => Vec::new(),
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "body": body,
            "mentions": mentions,
        }),
    )?;
    Ok(())
}

/// `applyProblem(db, pipelineId, document)`: why this document could not be applied here.
fn apply_problem(store: &Store, pipeline_id: &str, document: &Value) -> Outcome<Option<String>> {
    if store
        .read(|connection| get_pipeline(connection, pipeline_id))?
        .is_none()
    {
        return Ok(Some(PIPELINE_GONE.to_owned()));
    }
    let missing = missing_modules(store, document)?;
    if !missing.is_empty() {
        let which = if missing.len() == 1 {
            "a module"
        } else {
            "modules"
        };
        return Ok(Some(format!(
            "This change runs {which} this server does not have — {}. A suggestion carries a graph, not the code inside it: add the module here and approve it, then approve this.",
            missing.join(", ")
        )));
    }
    // Held to what a save holds them to (EO-610): approving this publishes them.
    let types = item_types_served(store, pipeline_id)?;
    let rules = document
        .get("pipeline")
        .and_then(|head| head.get("entryRules"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let problems = eo_engine::entry_rules::entry_rule_problems(
        &rules,
        &types,
        &entry_rule_kinds(),
        &eo_js::undefined_value(),
        &eo_js::undefined_value(),
    )
    .map_err(|error| Thrown(error.to_string()))?;
    Ok(problems.into_iter().next())
}

/// `registry.entryRuleKinds` as a `Map`.
fn entry_rule_kinds() -> Value {
    let entries: Vec<Value> = crate::ported::registry::entry_rule_kinds_view()
        .into_iter()
        .map(|kind| json!([kind.get("kind").cloned().unwrap_or(Value::Null), kind]))
        .collect();
    json!({ "$map": entries })
}

/// `itemTypesJudged(db, pipelineId, { serving: projectsServedByPipeline(db, pipelineId) })`:
/// every item type of every project the pipeline serves, as a `Map` keyed `packSlug:slug`, a
/// later project's type of the same key replacing an earlier one's where it stood.
fn item_types_served(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    let projects = projects_served_by_pipeline(store, pipeline_id)?;
    let mut entries: Vec<(String, Value)> = Vec::new();
    for project in projects {
        let types = store.read(|connection| {
            crate::ported::knowledge::item_types_for(connection, project.as_str()).map_err(refuse)
        })?;
        for entry in types {
            let key = format!(
                "{}:{}",
                template(entry.get("packSlug")),
                template(entry.get("slug")),
            );
            match entries.iter_mut().find(|(known, _)| *known == key) {
                Some(held) => held.1 = entry,
                None => entries.push((key, entry)),
            }
        }
    }
    let entries: Vec<Value> = entries
        .into_iter()
        .map(|(key, entry)| json!([key, entry]))
        .collect();
    Ok(json!({ "$map": entries }))
}

/// `listModules(db, true)`: every module's slug and id, by slug.
fn modules(store: &Store) -> Outcome<Vec<(String, String, Value)>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT slug, id, approved_at FROM modules ORDER BY modules.slug ASC",
            &[],
        )?
        .iter()
        .map(|row| {
            (
                text(&row[0]).unwrap_or_default(),
                text(&row[1]).unwrap_or_default(),
                crate::core::store::sql::js(&row[2]),
            )
        })
        .collect())
    })
}

/// `missingModules(db, document)`: the module slugs the document's steps name and this
/// installation has no row for, each once.
fn missing_modules(store: &Store, document: &Value) -> Outcome<Vec<String>> {
    let here = modules(store)?;
    let mut missing: Vec<String> = Vec::new();
    for step in steps_of(document) {
        if step.get("type").and_then(Value::as_str) != Some(MODULE) {
            continue;
        }
        let Some(Value::String(slug)) = step.get("entryAction") else {
            continue;
        };
        if !here.iter().any(|(known, _, _)| known == slug) && !missing.contains(slug) {
            missing.push(slug.clone());
        }
    }
    Ok(missing)
}

fn steps_of(document: &Value) -> &[Value] {
    document
        .get("steps")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `kindBinder(agents, projectId, existing)(step)`: the agent a document's step of a kind is
/// bound to here (EO-875).
fn bound_agent(
    agents: &Value,
    project_id: &Value,
    existing: &[Value],
    step: &Value,
) -> Outcome<Value> {
    if step.get("type").and_then(Value::as_str) != Some("agent") {
        return Ok(Value::Null);
    }
    let kind = step.get("ownerRole").cloned().unwrap_or(Value::Null);
    let kept = step
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| existing.iter().find(|held| held["id"].as_str() == Some(id)));
    if let Some(kept) = kept
        && !kept["agentId"].is_null()
    {
        let held =
            desktop_stepagents_rs::port::with_kind(agents.clone(), kept.clone()).map_err(Thrown)?;
        if held.get("ownerRole").unwrap_or(&Value::Null) == &kind {
            return Ok(kept["agentId"].clone());
        }
    }
    let agent = desktop_stepagents_rs::port::agent_for_kind(
        agents.clone(),
        kind,
        project_id.clone(),
        json!({}),
    )
    .map_err(Thrown)?;
    Ok(agent.map_or(Value::Null, |agent| agent["id"].clone()))
}

/// `value ?? null` for a field of a document's object.
fn or_null(fields: &Value, key: &str) -> Value {
    fields.get(key).cloned().unwrap_or(Value::Null)
}

/// `applyDocument(db, pipelineId, document, by)`: the version filed, or why nothing was.
fn apply_document(
    store: &Store,
    pipeline_id: &str,
    document: &Value,
    by: Option<&str>,
) -> Outcome<Result<Value, String>> {
    if let Some(problem) = apply_problem(store, pipeline_id, document)? {
        return Ok(Err(problem));
    }
    let by_slug = modules(store)?;
    let (existing, agents, project_id) = store.read(|connection| {
        Ok((
            list_steps_for_pipeline(connection, pipeline_id)?,
            Value::Array(list_agents(connection)?),
            get_pipeline(connection, pipeline_id)?
                .map_or(Value::Null, |pipeline| pipeline["projectId"].clone()),
        ))
    })?;
    let carried: Vec<&str> = steps_of(document)
        .iter()
        .filter_map(|step| step.get("id").and_then(Value::as_str))
        .collect();

    let mut steps: Vec<Map<String, Value>> = Vec::new();
    for step in steps_of(document) {
        let module_step = step.get("type").and_then(Value::as_str) == Some(MODULE);
        let entry_action = match step.get("entryAction") {
            Some(Value::String(slug)) if module_step => by_slug
                .iter()
                .find(|(known, _, _)| known == slug)
                .map_or_else(|| json!(slug), |(_, id, _)| json!(id)),
            other => other.cloned().unwrap_or(Value::Null),
        };
        let mut written = Map::new();
        written.insert("id".into(), or_null(step, "id"));
        written.insert("pipelineId".into(), json!(pipeline_id));
        written.insert("position".into(), or_null(step, "position"));
        written.insert("name".into(), or_null(step, "name"));
        written.insert("type".into(), or_null(step, "type"));
        written.insert(
            "agentId".into(),
            bound_agent(&agents, &project_id, &existing, step)?,
        );
        written.insert("entryAction".into(), entry_action);
        written.insert(
            "instructionsSummary".into(),
            or_null(step, "instructionsSummary"),
        );
        written.insert("isTerminal".into(), or_null(step, "isTerminal"));
        written.insert("planMode".into(), or_null(step, "planMode"));
        written.insert("results".into(), or_null(step, "results"));
        steps.push(written);
    }
    // What never travelled, exactly as it is.
    for step in &existing {
        let off_board = step["offBoard"] == Value::Bool(true);
        let id = step["id"].as_str().unwrap_or_default();
        if !off_board || carried.contains(&id) {
            continue;
        }
        let mut written = Map::new();
        for key in [
            "id",
            "pipelineId",
            "position",
            "name",
            "type",
            "agentId",
            "entryAction",
            "instructionsSummary",
            "isTerminal",
            "planMode",
        ] {
            written.insert(key.into(), or_null(step, key));
        }
        written.insert("pipelineId".into(), json!(pipeline_id));
        written.insert("offBoard".into(), Value::Bool(true));
        steps.push(written);
    }
    let routes: Vec<Map<String, Value>> = document
        .get("routes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|route| {
            let mut written = Map::new();
            written.insert("pipelineId".into(), json!(pipeline_id));
            for key in [
                "fromStepId",
                "resultKey",
                "label",
                "tone",
                "target",
                "position",
                "traversalLimit",
            ] {
                written.insert(key.into(), or_null(route, key));
            }
            written
        })
        .collect();
    let head = document.get("pipeline").cloned().unwrap_or(Value::Null);
    // Without the module pin an export carries (EO-772): a number on the suggesting machine.
    let entry_rules: Vec<Value> = head
        .get("entryRules")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|rule| {
            let mut rule = rule.clone();
            if let Value::Object(fields) = &mut rule {
                fields.shift_remove("moduleVersion");
            }
            rule
        })
        .collect();
    let options = GraphOptions {
        entry_step_id: match head.get("entryStepId") {
            None | Some(Value::Null) => None,
            Some(entry) => Some(entry.clone()),
        },
        entry_rules: Some(entry_rules),
        created_by: by.map(str::to_owned),
        ..GraphOptions::default()
    };
    let writer = std::sync::Arc::clone(store.writer());
    let replaced = store.write(|connection| {
        replace_pipeline_graph(connection, &writer, pipeline_id, &steps, &routes, &options)
    })?;
    Ok(match replaced {
        Ok(version) => Ok(version),
        Err(holding) => {
            let holding: Vec<String> = holding
                .iter()
                .map(|step| format!("\"{}\" has {}", step.step_name, step.count))
                .collect();
            Err(format!(
                "This change removes a step work is standing on: {}. Move that work first, then approve it.",
                holding.join(", ")
            ))
        }
    })
}

/// `suggestionDetailCommand(db, context, { itemId })`: what the admin reviewing a suggestion is
/// shown, or `{ suggestion: null }` for an item that is not one. `needs` is `galleryNeeds` over
/// `preflightImport` of the document, which reads the machine and so is the caller's.
pub fn detail(
    store: &Store,
    item_id: &str,
    needs: &dyn Fn(&Value) -> Outcome<Value>,
) -> Outcome<Value> {
    let Some((_, Some(found))) = read(store, item_id)? else {
        return Ok(json!({ "suggestion": null }));
    };
    let Found {
        item,
        spec,
        document,
    } = found;
    let pipeline_id = spec.pipeline_id.as_str();
    let diff = store.read(|connection| {
        let published = first(
            connection,
            "SELECT version_id, version_number FROM published_sections WHERE (published_sections.section = 'pipelines' AND published_sections.subject_id = ?1)",
            &[bound(pipeline_id)],
        )?;
        let current = first(
            connection,
            "SELECT pipeline_versions.id, pipeline_versions.number FROM pipelines JOIN pipeline_versions ON pipeline_versions.id = pipelines.current_version_id WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )?;
        // `published?.x ?? currentVersion(db, pipelineId)?.x ?? null`, each field on its own.
        let either = |index: usize| {
            published
                .as_ref()
                .map(|row| row[index].clone())
                .filter(|value| *value != Sql::Null)
                .or_else(|| current.as_ref().map(|row| row[index].clone()))
                .unwrap_or(Sql::Null)
        };
        let (against, number) = (either(0), crate::core::store::sql::js(&either(1)));
        let snapshot = match &against {
            Sql::Null => None,
            against => crate::core::jobs::versions::stored_snapshot(connection, against)
                .map_err(|error| refuse(error.to_string()))?,
        };
        let Some(snapshot) = snapshot.filter(|_| !number.is_null()) else {
            return Ok((number, Value::Null));
        };
        let published = super::versions::diffable(&number, &snapshot);
        let agents = Value::Array(list_agents(connection)?);
        let project_id = get_pipeline(connection, pipeline_id)?
            .map_or(Value::Null, |pipeline| pipeline["projectId"].clone());
        let existing = published["steps"].as_array().cloned().unwrap_or_default();
        let to = document_graph(&document, &number, &|step| {
            bound_agent(&agents, &project_id, &existing, step)
        })
        .map_err(|Thrown(error)| refuse(error))?;
        let from = without_pins(on_board(published));
        let diff = core_pipelineversions_rs::port::diff_versions(
            from,
            to,
            None,
            Some(super::versions::names_by_id(connection, "agents")?),
        )
        .map_err(refuse)?;
        Ok((number, diff))
    })?;
    let (number, diff) = diff;
    let needs = needs(&document)?;
    let author = match item.created_by.as_str() {
        None => Value::Null,
        Some(person) => store
            .read(|connection| {
                crate::core::channels::identity::people::get_person(connection, person)
            })?
            .map_or(Value::Null, |person| person["name"].clone()),
    };
    let here = modules(store)?;
    let unapproved: Vec<Value> = document["modules"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|module| {
            !here.iter().any(|(slug, _, approved)| {
                module["slug"].as_str() == Some(slug) && !approved.is_null()
            })
        })
        .map(|module| module["name"].clone())
        .collect();
    let problem = apply_problem(store, pipeline_id, &document)?;
    Ok(json!({
        "suggestion": {
            "itemId": item_id,
            "pipelineId": spec.pipeline_id,
            "pipelineName": spec.pipeline_name,
            "basedOn": spec.based_on,
            "publishedVersion": number,
            "diff": diff,
            "needs": needs,
            "unapprovedModules": unapproved,
            "author": author,
            "problem": problem,
        }
    }))
}

/// `onBoard(graph)`: the steps a document could have carried, and the routes out of them.
fn on_board(mut graph: Value) -> Value {
    let steps: Vec<Value> = graph["steps"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|step| step["offBoard"] != Value::Bool(true))
        .cloned()
        .collect();
    let routes: Vec<Value> = graph["routes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|route| {
            steps
                .iter()
                .any(|step| step["id"] == route["fromStepId"] && step["id"].is_string())
        })
        .cloned()
        .collect();
    graph["steps"] = Value::Array(steps);
    graph["routes"] = Value::Array(routes);
    graph
}

/// `withoutPins(graph)`: no step's module version, and no rule's.
fn without_pins(mut graph: Value) -> Value {
    if let Some(steps) = graph["steps"].as_array_mut() {
        for step in steps {
            if let Some(fields) = step.as_object_mut() {
                fields.insert("moduleVersion".into(), Value::Null);
            }
        }
    }
    if let Some(rules) = graph["entryRules"].as_array_mut() {
        for rule in rules {
            if let Some(fields) = rule.as_object_mut() {
                fields.shift_remove("moduleVersion");
            }
        }
    }
    graph
}

/// `{ number: number + 1, ...documentGraph(document, agentFor) }`: the document as the version
/// approving it would file, numbered so.
fn document_graph(
    document: &Value,
    number: &Value,
    agent_for: &dyn Fn(&Value) -> Outcome<Value>,
) -> Outcome<Value> {
    let mut steps = Vec::new();
    for step in steps_of(document) {
        let mut read = Map::new();
        for key in ["id", "position", "name", "type"] {
            read.insert(key.into(), or_null(step, key));
        }
        let agent = if step["type"] == "agent" {
            agent_for(step)?
        } else {
            Value::Null
        };
        read.insert("agentId".into(), agent);
        for key in [
            "entryAction",
            "instructionsSummary",
            "isTerminal",
            "planMode",
        ] {
            read.insert(key.into(), or_null(step, key));
        }
        read.insert("offBoard".into(), Value::Bool(false));
        if let Some(watch) = step.get("watch") {
            read.insert("watch".into(), watch.clone());
        }
        read.insert("moduleVersion".into(), Value::Null);
        read.insert("brief".into(), or_null(step, "brief"));
        let results: Vec<Value> = step["results"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|result| {
                let mut kept = Map::new();
                for key in ["key", "label", "tone", "requiresComment"] {
                    if let Some(value) = result.get(key) {
                        kept.insert(key.into(), value.clone());
                    }
                }
                Value::Object(kept)
            })
            .collect();
        read.insert("results".into(), Value::Array(results));
        steps.push(Value::Object(read));
    }
    let routes: Vec<Value> = document["routes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|route| {
            let mut read = Map::new();
            for key in [
                "fromStepId",
                "resultKey",
                "label",
                "target",
                "tone",
                "position",
            ] {
                if let Some(value) = route.get(key) {
                    read.insert(key.into(), value.clone());
                }
            }
            read.insert("traversalLimit".into(), or_null(route, "traversalLimit"));
            Value::Object(read)
        })
        .collect();
    // A version's number is a whole number the column holds.
    let next = number
        .as_i64()
        .map_or(Value::Null, |number| json!(number + 1));
    Ok(json!({
        "number": next,
        "steps": steps,
        "routes": routes,
        "entryRules": document["pipeline"]["entryRules"],
    }))
}

/// `divergenceCommand(db, { pipelineId })`: whether this machine's copy is its own, and the
/// line that says so.
pub fn divergence(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        let available = first(
            connection,
            "SELECT version_number FROM published_sections WHERE (published_sections.section = 'pipelines' AND published_sections.subject_id = ?1)",
            &[bound(pipeline_id)],
        )?
        .map_or(Value::Null, |row| crate::core::store::sql::js(&row[0]));
        let Some(version_id) = diverged_from(connection, pipeline_id)? else {
            return Ok(json!({ "diverged": false, "basedOn": null, "available": available, "line": null }));
        };
        let based_on = first(
            connection,
            "SELECT number FROM pipeline_versions WHERE pipeline_versions.id = ?1",
            &[bound(&version_id)],
        )?
        .map_or(Value::Null, |row| crate::core::store::sql::js(&row[0]));
        let line = core_suggestions_rs::port::diverged_line(
            json!({ "basedOn": based_on, "available": available }),
        )
        .map_err(refuse)?;
        Ok(json!({ "diverged": true, "basedOn": based_on, "available": available, "line": line }))
    })
}

/// `divergence(db, pipelineId)?.versionId`: the version a diverged pipeline was made from (`""`
/// where the row names none), or `None` where it has not diverged.
pub(crate) fn diverged_from(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<String>> {
    let Some(row) = first(
        connection,
        "SELECT diverged_from_version_id, diverged_at FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    if row[1] == Sql::Null {
        return Ok(None);
    }
    Ok(Some(text(&row[0]).unwrap_or_default()))
}

/// `isDiverged(db, pipelineId)`: the organisation's publishes no longer reach this pipeline.
pub fn is_diverged(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<bool> {
    Ok(diverged_from(connection, pipeline_id)?.is_some())
}

/// `call pack.suggestions.<method>` (what `shell/coreLoop.ts`' `suggestionAnswers` answered until
/// W8 C4a), answered by the core: `refusal` the sentence or `null`, `settle` `null` once it has
/// written.
pub fn answer(store: &Store, method: &str, args: &Value) -> Option<Result<Value, String>> {
    let named = |key: &str| match args.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(other) => template(Some(other)),
        None => "undefined".to_owned(),
    };
    let (item_id, result_key) = (named("itemId"), named("resultKey"));
    match method {
        "refusal" => Some(refusal(store, &item_id, &result_key).map_err(|Thrown(error)| error)),
        "settle" => Some(
            settle(store, &item_id, &result_key)
                .map(|()| Value::Null)
                .map_err(|Thrown(error)| error),
        ),
        _ => None,
    }
}
