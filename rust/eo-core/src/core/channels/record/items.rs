//! W8 LB-1: the record's half of what a device asks about an item it holds as a replica
//! (`record/serveRecord.ts`): `record:createItem` (`serveCreateItem`, EO-433: a module's run on a
//! device asking for a work item), `record:changeDependencies` (`serveChangeDependencies`,
//! EO-600: what an item waits for) and `record:updateItemType` (`serveUpdateItemType`, EO-735: a
//! rename, or a project's own fields on a pack's type).
//!
//! Each answers a refusal rather than failing the request for anything it will not do, and each
//! judges on the record's own rows, never on the device's word (invariant 5): the lease, the
//! module's manifest as the record holds it, the person the device belongs to, the whole graph.

use serde_json::{Value, json};

use super::Record;
use super::apply::upsert_reported_run;
use super::changes::{record_comment, record_item};
use super::people::{judge_on_group_step, person_of_device};
use super::shape::{Shape, list, optional, or, or_null};
use crate::core::channels::commands::field;
use crate::core::channels::making::creation::{ModuleRun, create_item_from_module_here};
use crate::core::channels::making::payload::{
    dependency_gate_on_item, dependency_on_item, module_creation, read_as,
};
use crate::core::record::gated::record_lines;
use crate::core::repo;
use crate::core::roles::dependency_change::{change_dependencies_of, summarise_dependency_change};
use crate::core::roles::item_type_commands::{get_item_type, update_item_type_command};
use crate::core::roles::module_reads::get_module;
use crate::core::store::items::get_item;
use crate::core::store::sql::{all, bound, first};
use crate::core::store::{Outcome, Store, Thrown, comments, leases, runs};

fn text(value: &Value, key: &str) -> String {
    field(value, key).as_str().unwrap_or_default().to_owned()
}

fn object(keys: Vec<(&'static str, Shape)>) -> Shape {
    Shape::Object(keys)
}

fn device() -> (&'static str, Shape) {
    ("deviceId", Shape::Filled)
}

fn creation(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    read_as(&module_creation(), value, issues)
}

fn on_item(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    read_as(&dependency_on_item(), value, issues)
}

fn gate(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    read_as(&dependency_gate_on_item(), value, issues)
}

/// `record:createItem`'s request.
pub fn create_item_payload() -> Shape {
    object(vec![
        device(),
        ("originItemId", Shape::Filled),
        ("moduleId", Shape::Filled),
        ("run", super::payloads::run_command()),
        ("creation", Shape::Custom(creation)),
        ("atCap", or(Shape::Flag, || json!(false))),
    ])
}

/// `record:changeDependencies`' request.
pub fn change_dependencies_payload() -> Shape {
    object(vec![
        device(),
        ("itemId", Shape::Filled),
        ("add", or(list(Shape::Custom(on_item)), || json!([]))),
        ("remove", or(list(Shape::Filled), || json!([]))),
        ("update", or(list(Shape::Custom(gate)), || json!([]))),
        ("why", or_null(Shape::Text)),
    ])
}

/// `record:updateItemType`'s request; `fields` as `SpecFieldDraftSchema` writes each.
pub fn update_item_type_payload() -> Shape {
    object(vec![
        device(),
        ("id", Shape::Filled),
        ("label", optional(Shape::Filled)),
        ("plural", optional(Shape::Filled)),
        ("container", optional(Shape::Flag)),
        (
            "fields",
            optional(list(object(vec![
                ("name", Shape::Filled),
                (
                    "kind",
                    Shape::OneOf(&["string", "number", "boolean", "string list"]),
                ),
                ("required", Shape::Flag),
            ]))),
        ),
        ("actionOverrides", Shape::Unknown),
    ])
}

/// `serveCreateItem(context, payload)`: the item this record's, the asking device holding it, the
/// module one this record holds, approved and declaring `needs.create`, the run a run on that
/// item; then the run written and `postModuleCreation` through the creation door, on this
/// record's tables.
pub async fn serve_create_item(context: &Record, payload: &Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    let refuse = |reason: String| json!({ "created": false, "reason": reason });

    let Some(origin) =
        store.read(|connection| get_item(connection, &text(payload, "originItemId")))?
    else {
        return Ok(refuse(
            "this record no longer has the item that run is on, so nothing can be created from it."
                .to_owned(),
        ));
    };
    let key = text(&origin, "key");
    let lease = leases::lease_for(store, &text(&origin, "id"))?;
    if lease.is_null() || field(&lease, "deviceId") != field(payload, "deviceId") {
        return Ok(refuse(format!(
            "this machine does not hold {key} on the record, so a run on it may not create work."
        )));
    }

    let module = get_module(store, &text(payload, "moduleId"))?;
    let Some(module) = module.filter(|module| {
        field(module, "archivedAt").is_null() && !field(module, "approvedAt").is_null()
    }) else {
        return Ok(refuse(
            "this record holds no approved module with that id, so it cannot say that one may create work."
                .to_owned(),
        ));
    };
    if field(field(field(&module, "manifest"), "needs"), "create") != &Value::Bool(true) {
        return Ok(refuse(format!(
            "\"{}\" does not declare needs.create in its manifest, so it may not create items.",
            text(&module, "name")
        )));
    }

    let run = field(payload, "run");
    if field(run, "itemId") != field(&origin, "id") {
        return Ok(refuse(format!("that run is not a run on {key}.")));
    }
    if let Some(held) = runs::get_run(store, &text(run, "runId"))?
        && field(&held, "itemId") != field(&origin, "id")
    {
        return Ok(refuse(format!("that run is not a run on {key}.")));
    }

    let written = async {
        upsert_reported_run(store, run)?;
        // The record runs the pipeline's module entry rules itself (EO-736).
        let checker = crate::core::supervisor::install::installed().and_then(|supervisor| {
            crate::core::supervisor::module_steps::creation_checker(&supervisor)
        });
        let (module_id, module_name, run_id) = (
            text(&module, "id"),
            text(&module, "name"),
            text(run, "runId"),
        );
        create_item_from_module_here(
            store,
            checker.as_ref(),
            &ModuleRun {
                module_id: &module_id,
                module_name: &module_name,
                item: &origin,
                run_id: Some(&run_id),
            },
            field(payload, "creation"),
            field(payload, "atCap") == &Value::Bool(true),
        )
        .await
    }
    .await;
    let answer = match written {
        Ok(answer) => answer,
        Err(Thrown(error)) => {
            return Ok(refuse(format!("the item could not be written: {error}")));
        }
    };
    // Every device and every open browser is told to ask again, which is how the new item
    // reaches the desktop whose module asked for it.
    if field(&answer, "created") == &Value::Bool(true)
        && field(&answer, "existing") != &Value::Bool(true)
    {
        store.push("items:changed", json!({}));
    }
    Ok(answer)
}

/// `itemsMidAdoption(db).has(itemId)`: the item is on a project still arriving.
fn arriving(store: &Store, item_id: &str) -> Outcome<bool> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT 1 FROM items INNER JOIN projects ON projects.id = items.project_id \
             WHERE items.id = ?1 AND projects.adopting_at IS NOT NULL",
            &[bound(item_id)],
        )?
        .is_some())
    })
}

/// `serveChangeDependencies(context, payload)`: the change judged against the whole graph and
/// written whole or not at all, filed under the person the asking device belongs to; on a step
/// that waits on a group, only by the person holding the item (EO-368), said on the item.
pub fn serve_change_dependencies(store: &Store, payload: &Value) -> Outcome<Value> {
    let refuse = |problem: String| json!({ "changed": false, "problem": problem, "item": null, "comment": null, "dependencies": null });
    let Some(person) =
        store.read(|connection| person_of_device(connection, &text(payload, "deviceId")))?
    else {
        return Ok(refuse(
            "this record does not know the device that asked, so it changed nothing.".to_owned(),
        ));
    };
    let person_id = text(&person, "id");
    let Some(current) = store.read(|connection| get_item(connection, &text(payload, "itemId")))?
    else {
        return Ok(refuse(
            "this record no longer has that item, so nothing was changed.".to_owned(),
        ));
    };
    let item_id = text(&current, "id");
    if arriving(store, &item_id)? {
        return Ok(refuse(
            "the project this item is on is still arriving on the record, so what it waits for cannot be changed yet."
                .to_owned(),
        ));
    }

    let not_permitted = store.read(|connection| {
        judge_on_group_step(connection, &current, Some(&person_id), "change", None)
    })?;
    if let Some(refusal) = not_permitted {
        let line = record_lines::step_refusal_line(
            text(&current, "key"),
            "edit".to_owned(),
            refusal,
            json!(person_id),
        )
        .map_err(Thrown)?;
        let line = line.as_str().unwrap_or_default().to_owned();
        comments::post_comment(
            store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "body": line,
                "mentions": [{ "type": "human", "personId": person_id }],
                "parseBodyMentions": false,
            }),
        )?;
        store.push("items:changed", json!({ "itemId": item_id }));
        return Ok(refuse(line));
    }

    let warn = |item: &Value, dependency: &Value, step: &str| {
        crate::pack::reached_gate_warning(store, item, dependency, step)
    };
    let outcome = change_dependencies_of(
        store,
        &warn,
        &item_id,
        &json!({
            "add": field(payload, "add"),
            "remove": field(payload, "remove"),
            "update": field(payload, "update"),
        }),
        &text(&person, "name"),
        field(payload, "why").as_str(),
    )?;
    if field(&outcome, "ok") != &Value::Bool(true) {
        return Ok(refuse(text(&outcome, "reason")));
    }
    let applied = field(&outcome, "applied");
    if applied.is_null() {
        return Ok(
            json!({ "changed": false, "problem": null, "item": null, "comment": null, "dependencies": null }),
        );
    }
    let item = field(applied, "item");
    let changed_id = text(item, "id");
    // Every device and every open browser is told to ask again, which is how the change reaches
    // the desktops that did not ask for it.
    store.push("items:changed", json!({ "itemId": changed_id }));
    let wire = store.read(|connection| {
        let edges = all(
            connection,
            "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps",
            &[],
        )?;
        record_item(connection, item, &edges)
    })?;
    Ok(json!({
        "changed": true,
        "problem": null,
        "item": wire,
        "comment": record_comment(store, field(applied, "comment"))?,
        "dependencies": summarise_dependency_change(applied),
    }))
}

/// `UPDATE_ITEM_TYPE_NOT_AN_ADMIN`.
const NOT_AN_ADMIN: &str =
    "only an administrator of your organisation can change a project's item types on its record.";

/// `serveUpdateItemType(context, payload)`: an admin's device's change to a type this record holds,
/// judged and written as `itemTypes:update` writes one here, against this record's items; answered
/// with the type as the pull carries it.
pub fn serve_update_item_type(store: &Store, payload: &Value) -> Outcome<Value> {
    let refuse = |problem: String| json!({ "type": null, "problem": problem });
    let Some(person) =
        store.read(|connection| person_of_device(connection, &text(payload, "deviceId")))?
    else {
        return Ok(refuse(
            "this record does not know the device that asked, so it changed nothing.".to_owned(),
        ));
    };
    if field(&person, "isAdmin") != &Value::Bool(true) {
        return Ok(refuse(NOT_AN_ADMIN.to_owned()));
    }
    let gone =
        || refuse("this record no longer has that item type, so nothing was changed.".to_owned());
    let id = text(payload, "id");
    let Some(existing) = get_item_type(store, &id)? else {
        return Ok(gone());
    };
    if let Some(project_id) = field(&existing, "projectId").as_str()
        && store.read(|connection| {
            Ok(repo::projects::get_project(connection, project_id)?
                .is_some_and(|project| !field(&project, "adoptingAt").is_null()))
        })?
    {
        return Ok(refuse(
            "the project this item type is on is still arriving on the record, so it cannot be changed yet."
                .to_owned(),
        ));
    }

    let mut input = serde_json::Map::new();
    input.insert("id".into(), json!(id));
    for key in ["label", "plural", "container", "fields", "actionOverrides"] {
        if let Some(value) = payload.get(key) {
            input.insert(key.into(), value.clone());
        }
    }
    let answer = update_item_type_command(store, &Value::Object(input))?;
    if field(&answer, "type").is_null() {
        return Ok(refuse(
            field(&answer, "problem")
                .as_str()
                .unwrap_or("it was refused.")
                .to_owned(),
        ));
    }
    Ok(match get_item_type(store, &id)? {
        None => gone(),
        Some(updated) => json!({ "type": updated, "problem": null }),
    })
}
