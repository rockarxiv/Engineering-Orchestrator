//! What intake leaves on an item (`roles/intake.ts`, KAN-32, KAN-147): its understanding and
//! settled decisions pinned on a container, or its classification of a leaf proposed for a person
//! to approve — with the item's type and spec written as the answer says, and only where the
//! project's type accepts what that leaves on the item. An answer EO cannot apply is said in a
//! note mentioning the person (invariant 8), and nothing is written.

use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bind, bound, js, json_column, json_text};
use crate::core::store::{Outcome, Store, Thrown, comments};

use super::proposal::PROPOSAL_KIND;
use super::spec_issues::{format_issues, spec_issues};
use super::{agent_author, field, template, text, thrown};

/// `ItemType`, as far as intake reads one.
#[derive(Debug, Clone)]
pub struct ItemType {
    pub id: Value,
    pub pack_slug: String,
    pub slug: String,
    pub container: bool,
    pub spec_shape: Value,
}

const TYPE_COLUMNS: &str = "id, pack_slug, slug, container, spec_shape";

fn type_of(row: &[rusqlite::types::Value]) -> rusqlite::Result<ItemType> {
    let shape = json_column(&row[4], "item_types.spec_shape")?;
    Ok(ItemType {
        id: js(&row[0]),
        pack_slug: template(Some(&js(&row[1]))),
        slug: template(Some(&js(&row[2]))),
        container: crate::core::store::sql::boolean(&row[3]),
        spec_shape: crate::ported::items::spec_shape_of(&shape),
    })
}

/// `inScope(projectId)`.
fn scope(project_id: &Value) -> (&'static str, Vec<rusqlite::types::Value>) {
    if project_id.is_null() {
        ("item_types.project_id IS NULL", Vec::new())
    } else {
        ("item_types.project_id = ?1", vec![bind(project_id)])
    }
}

/// `resolveItemType(db, projectId, slug)`: the one type of that slug in the project's scope, or
/// the sentence saying why there is none (two packs ship it, or the project has no such type).
///
/// `pack` is the pack a qualified name (`ItemTypeRef`) names, `None` for a bare slug.
pub fn resolve_item_type(
    store: &Store,
    project_id: &Value,
    slug: &str,
    pack: Option<&str>,
) -> Outcome<Result<ItemType, String>> {
    store.read(|connection| resolve_item_type_on(connection, project_id, slug, pack))
}

/// [`resolve_item_type`] on a connection already open (rust/W8.md LE-2: a module's read of a
/// run's result key, which reads on the store its own caller holds).
pub fn resolve_item_type_on(
    connection: &rusqlite::Connection,
    project_id: &Value,
    slug: &str,
    pack: Option<&str>,
) -> rusqlite::Result<Result<ItemType, String>> {
    {
        let (scoped, mut parameters) = scope(project_id);
        let mut condition = scoped.to_owned();
        if let Some(pack) = pack {
            parameters.push(bound(pack));
            condition = format!(
                "{condition} AND item_types.pack_slug = ?{}",
                parameters.len()
            );
        }
        parameters.push(bound(slug));
        let at = parameters.len();
        let matches = all(
            connection,
            &format!(
                "SELECT {TYPE_COLUMNS} FROM item_types WHERE ({condition} AND item_types.slug = ?{at}) ORDER BY item_types.pack_slug ASC"
            ),
            &parameters,
        )?
        .iter()
        .map(|row| type_of(row))
        .collect::<rusqlite::Result<Vec<_>>>()?;
        if matches.len() == 1 {
            return Ok(Ok(matches
                .into_iter()
                .next()
                .unwrap_or_else(|| unreachable!())));
        }
        if matches.len() > 1 {
            let spellings = matches
                .iter()
                .map(|found| format!("\"{}:{}\"", found.pack_slug, found.slug))
                .collect::<Vec<_>>()
                .join(" and ");
            return Ok(Err(format!(
                "More than one pack ships a \"{slug}\" item type here — {spellings}. Say which one you mean."
            )));
        }
        let (scoped, parameters) = scope(project_id);
        let known: Vec<String> = all(
            connection,
            &format!(
                "SELECT slug FROM item_types WHERE {scoped} ORDER BY item_types.created_at ASC, item_types.slug ASC"
            ),
            &parameters,
        )?
        .iter()
        .map(|row| template(Some(&js(&row[0]))))
        .collect();
        let alternatives = if known.is_empty() {
            "this project has no item types at all.".to_owned()
        } else {
            format!("this project has {}.", known.join(", "))
        };
        let asked = match pack {
            None => format!("\"{slug}\""),
            Some(pack) => format!("\"{pack}:{slug}\""),
        };
        Ok(Err(format!(
            "There is no {asked} item type here — {alternatives}"
        )))
    }
}

/// `updateItem(db, id, { spec, typeId? })`: the patch, and `updatedAt` now.
fn update_item(
    store: &Store,
    item_id: &Value,
    spec: &Value,
    type_id: Option<&Value>,
) -> Outcome<()> {
    let now = store.now();
    store.write(|transaction| {
        match type_id {
            Some(type_id) => transaction.execute(
                "UPDATE items SET updated_at = ?1, spec = ?2, type_id = ?3 WHERE items.id = ?4",
                rusqlite::params_from_iter([
                    rusqlite::types::Value::Integer(now),
                    json_text(spec),
                    bind(type_id),
                    bind(item_id),
                ]),
            )?,
            None => transaction.execute(
                "UPDATE items SET updated_at = ?1, spec = ?2 WHERE items.id = ?3",
                rusqlite::params_from_iter([
                    rusqlite::types::Value::Integer(now),
                    json_text(spec),
                    bind(item_id),
                ]),
            )?,
        };
        Ok(())
    })?;
    match super::reads::get_item(store, &template(Some(item_id)))? {
        Some(_) => Ok(()),
        None => Err(Thrown(format!(
            "no item {} to update",
            template(Some(item_id))
        ))),
    }
}

/// `{ ...(item.spec ?? {}), ...settled }`.
fn merged(item: &Value, settled: &Value) -> Value {
    let mut out = Map::new();
    match field(item, "spec") {
        Some(Value::Object(spec)) => out.extend(spec.clone()),
        Some(Value::Array(entries)) => {
            for (index, entry) in entries.iter().enumerate() {
                out.insert(index.to_string(), entry.clone());
            }
        }
        Some(Value::String(text)) => {
            for (index, unit) in text.encode_utf16().enumerate() {
                out.insert(index.to_string(), json!(String::from_utf16_lossy(&[unit])));
            }
        }
        _ => {}
    }
    if let Value::Object(settled) = settled {
        out.extend(settled.clone());
    }
    Value::Object(out)
}

/// `IntakeAnswerSchema`: a plain object with a non-empty `type` and `ready: true`.
fn intake_answer(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    if object.get("ready") != Some(&Value::Bool(true)) {
        return None;
    }
    object
        .get("type")
        .and_then(Value::as_str)
        .filter(|kind| !kind.is_empty())
        .map(str::to_owned)
}

fn filled(value: &Value, key: &str) -> Option<String> {
    text(value, key)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// `ContainerIntakeSchema`: the understanding, and the settled decisions (none where absent).
fn container_intake(value: &Value) -> Option<(String, Vec<(String, String)>)> {
    let understanding = filled(value, "understanding")?;
    let decisions = match field(value, "decisions") {
        None => Vec::new(),
        Some(Value::Array(decisions)) => decisions
            .iter()
            .map(|decision| {
                decision.as_object()?;
                Some((filled(decision, "topic")?, filled(decision, "decision")?))
            })
            .collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };
    Some((understanding, decisions))
}

/// `LeafIntakeSchema`: the title and body.
fn leaf_intake(value: &Value) -> Option<(String, String)> {
    let title = filled(value, "title")?;
    let body = text(value, "body")?.to_owned();
    Some((title, body))
}

/// `postUnapplied(db, item, runId, body)`: EO's note that the answer was left alone.
fn post_unapplied(store: &Store, item: &Value, run_id: &str, body: String) -> Outcome<()> {
    comments::post_comment(
        store,
        &json!({
            "itemId": field(item, "id").cloned().unwrap_or(Value::Null),
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "mentions": [{ "type": "human" }],
            "body": body,
        }),
    )?;
    Ok(())
}

/// `withShapeDefaults(shape, specFromAnswer(shape, answer))`.
fn settled_spec(shape: &Value, answer: &Value) -> Outcome<Value> {
    let from_answer = core_schemas_intake_rs::port::spec_from_answer(shape.clone(), answer.clone())
        .map_err(thrown)?;
    core_schemas_specshape_rs::port::with_shape_defaults(shape.clone(), from_answer).map_err(thrown)
}

/// `postIntakeSummary(db, item, agentId, runId, parsedResult)`.
pub fn post_intake_summary(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let Some(kind) = intake_answer(parsed_result) else {
        return Ok(());
    };
    let project = field(item, "projectId").cloned().unwrap_or(Value::Null);
    let found = match resolve_item_type(store, &project, &kind, None)? {
        Ok(found) => found,
        Err(problem) => {
            return post_unapplied(
                store,
                item,
                run_id,
                format!(
                    "Intake read this as a **{kind}**, which EO could not apply, so its classification was left alone. {problem}"
                ),
            );
        }
    };
    let slug = &found.slug;
    if found.container {
        let Some((understanding, decisions)) = container_intake(parsed_result) else {
            return post_unapplied(
                store,
                item,
                run_id,
                format!(
                    "Intake answered about **{slug}** as one ticket, but this project's {slug} type is a container, which holds work rather than being work. Its classification was left alone."
                ),
            );
        };
        let settled = settled_spec(&found.spec_shape, parsed_result)?;
        let merged = merged(item, &settled);
        let issues = spec_issues(&found.spec_shape, Some(&merged))?;
        if !issues.is_empty() {
            return post_unapplied(
                store,
                item,
                run_id,
                format!(
                    "Intake understood this as a **{slug}**, and a {slug} does not accept what that left on the ticket, so nothing was written:\n{}",
                    format_issues(&issues)?
                ),
            );
        }
        if settled
            .as_object()
            .is_some_and(|settled| !settled.is_empty())
        {
            update_item(
                store,
                field(item, "id").unwrap_or(&Value::Null),
                &merged,
                None,
            )?;
        }
        let item_id = field(item, "id").cloned().unwrap_or(Value::Null);
        comments::post_comment(
            store,
            &json!({
                "itemId": item_id, "runId": run_id, "author": agent_author(agent_id),
                "kind": "note", "pinned": true, "body": understanding,
            }),
        )?;
        for (topic, decision) in decisions {
            comments::post_comment(
                store,
                &json!({
                    "itemId": item_id, "runId": run_id, "author": agent_author(agent_id),
                    "kind": "decision", "pinned": true, "body": format!("**{topic}** — {decision}"),
                }),
            )?;
        }
        return Ok(());
    }
    let Some(leaf) = leaf_intake(parsed_result) else {
        return post_unapplied(
            store,
            item,
            run_id,
            format!(
                "Intake answered about **{slug}** as something to decompose, but this project's {slug} type is not a container, so there was nothing to do with the answer. Mark the type as a container, or ask for this again."
            ),
        );
    };
    post_classification_proposal(store, item, agent_id, run_id, &found, &leaf, parsed_result)
}

/// `postClassificationProposal(...)`: the leaf's type and spec written, and the classification
/// proposed for a person to approve.
fn post_classification_proposal(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    found: &ItemType,
    leaf: &(String, String),
    answer: &Value,
) -> Outcome<()> {
    let spec = settled_spec(&found.spec_shape, answer)?;
    let merged = merged(item, &spec);
    let issues = spec_issues(&found.spec_shape, Some(&merged))?;
    let slug = &found.slug;
    if !issues.is_empty() {
        return post_unapplied(
            store,
            item,
            run_id,
            format!(
                "Intake read this as a **{slug}**, and this ticket carries fields a {slug} does not accept, so its classification was left alone:\n{}",
                format_issues(&issues)?
            ),
        );
    }
    update_item(
        store,
        field(item, "id").unwrap_or(&Value::Null),
        &merged,
        Some(&found.id),
    )?;
    comments::post_comment(
        store,
        &json!({
            "itemId": field(item, "id").cloned().unwrap_or(Value::Null),
            "runId": run_id,
            "author": agent_author(agent_id),
            "kind": PROPOSAL_KIND,
            "mentions": [{ "type": "human" }],
            "body": render_classification(found, leaf, &spec)?,
        }),
    )?;
    Ok(())
}

/// `renderField(field, value, headed)`.
fn render_field(spec_field: &Value, value: Option<&Value>, headed: bool) -> Vec<String> {
    let label = template(field(spec_field, "label"));
    if text(spec_field, "kind") == Some("string list") {
        let entries: Vec<&str> = match value {
            Some(Value::Array(entries)) => entries
                .iter()
                .filter_map(Value::as_str)
                .filter(|entry| !crate::ported::js_trim(entry).is_empty())
                .collect(),
            _ => Vec::new(),
        };
        if entries.is_empty() {
            return Vec::new();
        }
        let bullets = entries.iter().map(|entry| format!("- {entry}"));
        let mut lines = if headed {
            vec![String::new(), format!("**{label}:**"), String::new()]
        } else {
            vec![String::new()]
        };
        lines.extend(bullets);
        return lines;
    }
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => {
            let said = template(Some(value));
            if crate::ported::js_trim(&said).is_empty() {
                Vec::new()
            } else {
                vec![String::new(), format!("**{label}:** {said}")]
            }
        }
    }
}

/// `renderClassification(type, leaf, spec)`.
fn render_classification(
    found: &ItemType,
    leaf: &(String, String),
    spec: &Value,
) -> Outcome<String> {
    let mut lines = vec![
        format!(
            "I'm treating this as a **{}** — one ticket, no decomposition.",
            found.slug
        ),
        String::new(),
        format!("**{}**", leaf.0),
        String::new(),
        leaf.1.clone(),
    ];
    let mut labelled = false;
    for spec_field in
        core_schemas_specshape_rs::port::spec_fields(found.spec_shape.clone()).map_err(thrown)?
    {
        let name = template(field(&spec_field, "name"));
        let rendered = render_field(&spec_field, field(spec, &name), labelled);
        if rendered.is_empty() {
            continue;
        }
        lines.extend(rendered);
        if text(&spec_field, "kind") != Some("string list") {
            labelled = true;
        }
    }
    lines.push(String::new());
    lines.push("Approve to move this straight to to-do, or reply saying what to change — including the type, if I guessed wrong.".to_owned());
    Ok(lines.join("\n"))
}
