//! A module's `ctx.create` (`modules/moduleCreations.ts`'s `postModuleCreation`, EO-412, EO-777,
//! EO-780): an item filed from a module step's run on another, through the creation door, by the
//! record that owns the item it ran on — this database's, or the organisation's
//! (`record:createItem`, asked of it by the device record).
//!
//! Every refusal is a sentence the module's transcript says (invariant 8), and a refusal after
//! anything is written takes it all back (`CreationRefused`): the item, its edges, its origin and
//! the engine's two lines are written together or not at all. A repeat of a creation the run made
//! before (`idempotencyKey`) answers with the item it made, adding only the edges it now names.

use serde_json::{Map, Value, json};

use super::door::with_creation_checks;
use crate::core::jobs::entry::EntryChecker;
use crate::core::jobs::run_module::MAX_CREATIONS_PER_RUN;
use crate::core::roles::dependency_change::{
    ReachedGateWarning, add_edge, circular_refusal, gate_warnings, list_all_dependencies,
    list_dependencies, post_gate_warnings,
};
use crate::core::roles::discussion_apply::{apply_new_item, resolve_depends_on};
use crate::core::roles::item_create::resolve_type;
use crate::core::store::sql::{bind, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, refuse};

/// `MAX_ITEM_GENERATION`.
const MAX_ITEM_GENERATION: i64 = 3;

/// `MODULE_CREATION_WAITS`.
const WAITS: [&str; 3] = ["none", "this_waits", "created_waits"];

/// `NEW_ITEM`: the item not yet made, as a cycle names it.
const NEW_ITEM: &str = "the new item";

/// The run a creation is asked from (`ModuleCommentContext`): the module, the item it ran on and
/// the run.
pub struct ModuleRun<'a> {
    pub module_id: &'a str,
    pub module_name: &'a str,
    pub item: &'a Value,
    pub run_id: Option<&'a str>,
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn text(value: &Value, key: &str) -> String {
    field(value, key).as_str().unwrap_or_default().to_owned()
}

fn refused(reason: impl Into<String>) -> Value {
    json!({ "created": false, "reason": reason.into() })
}

/// `withWarnings(warnings)` spread onto an answer.
fn with_warnings(mut answer: Value, warnings: &[String]) -> Value {
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
    }
    answer
}

/// `trialCreationRefusal(key)`.
pub fn trial_creation_refusal(key: &str) -> String {
    format!(
        "{key} is a trial item, filed to test a pipeline draft, and an item created from it would be live work that outlives the trial — so nothing was created."
    )
}

/// `creationCapRefusal()`.
fn creation_cap_refusal() -> String {
    format!(
        "a module may create {MAX_CREATIONS_PER_RUN} items in one run, and this run has created them all."
    )
}

/// `creationWaitRefusal()`.
fn creation_wait_refusal() -> String {
    format!(
        "wait is one of {}.",
        WAITS
            .iter()
            .map(|wait| format!("\"{wait}\""))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Why a creation stopped inside its transaction: a sentence (`CreationRefused`), or a throw.
enum Stop {
    Refused(String),
    Thrown(Thrown),
}

impl From<Thrown> for Stop {
    fn from(thrown: Thrown) -> Self {
        Stop::Thrown(thrown)
    }
}

/// `createdItemFor(db, originItemId, idempotencyKey)?.itemId`.
fn created_item_for(store: &Store, origin_id: &str, key: &Value) -> Outcome<Option<Value>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT item_id FROM item_origins WHERE (item_origins.origin_item_id = ?1 AND item_origins.idempotency_key = ?2) LIMIT 1",
            &[bound(origin_id), bind(key)],
        )?
        .map(|row| js(&row[0])))
    })
}

/// `itemsCreatedByRun(db, runId)`.
fn items_created_by_run(store: &Store, run_id: &str) -> Outcome<i64> {
    store.read(|connection| {
        connection.query_row(
            "SELECT count(*) FROM item_origins WHERE item_origins.run_id = ?1",
            [run_id],
            |row| row.get(0),
        )
    })
}

/// `itemGeneration(db, itemId)`.
fn item_generation(store: &Store, item_id: &str) -> Outcome<i64> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT generation FROM item_origins WHERE item_origins.item_id = ?1 LIMIT 1",
            &[bound(item_id)],
        )?
        .and_then(|row| js(&row[0]).as_i64())
        .unwrap_or(0))
    })
}

fn get_item(store: &Store, id: &Value) -> Outcome<Option<Value>> {
    let id = id.as_str().unwrap_or_default().to_owned();
    store.read(|connection| crate::core::store::items::get_item(connection, &id))
}

/// `hasEdge(db, item, dependsOn)`.
fn has_edge(store: &Store, item: &Value, depends_on: &Value) -> Outcome<bool> {
    let edges = store.read(|connection| list_dependencies(connection, field(item, "id")))?;
    Ok(edges
        .iter()
        .any(|edge| &edge.depends_on_id == field(depends_on, "id")))
}

/// `ensureEdge(db, item, dependsOn, gate)`: the edge, unless it is there already.
fn ensure_edge(
    store: &Store,
    item: &Value,
    depends_on: &Value,
    gate: &Value,
) -> Outcome<Option<String>> {
    if has_edge(store, item, depends_on)? {
        return Ok(None);
    }
    add_edge(store, item, depends_on, gate)
}

/// `ensureWaitEdge(db, origin, created, wait)`.
fn ensure_wait_edge(
    store: &Store,
    origin: &Value,
    created: &Value,
    wait: &str,
) -> Outcome<Option<String>> {
    let finished = json!({ "wait": "finished" });
    match wait {
        "this_waits" => ensure_edge(store, origin, created, &finished),
        "created_waits" => ensure_edge(store, created, origin, &finished),
        _ => Ok(None),
    }
}

/// `contradictsWait(origin, wait, dependencies)`.
fn contradicts_wait(origin: &Value, wait: &str, dependencies: &[Value]) -> Option<String> {
    if wait != "created_waits" {
        return None;
    }
    let named = dependencies
        .iter()
        .find(|other| field(field(other, "item"), "id") == field(origin, "id"))?;
    let rule = text(field(named, "gate"), "wait");
    if rule == "finished" {
        return None;
    }
    let key = text(origin, "key");
    Some(format!(
        "wait: \"created_waits\" says the new item waits for {key} to finish, and dependsOn names {key} with wait: \"{rule}\", so it is not clear what the new item should wait for, and nothing was created. Leave {key} out of dependsOn, or leave wait out and say the rule in dependsOn."
    ))
}

/// `asEntry(item, gate)`: an edge as `applyNewItem` is handed one.
fn as_entry(item: &Value, gate: &Value) -> Value {
    match text(gate, "wait").as_str() {
        "finished" => field(item, "key").clone(),
        "reached" => {
            json!({ "item": field(item, "key"), "wait": "reached", "step": field(gate, "stepId") })
        }
        _ => json!({ "item": field(item, "key"), "wait": "none" }),
    }
}

/// `circularBeforeCreating(db, origin, wait, waitedFor)`: the loop the new item's edges would close,
/// asked before anything is written, in keys.
fn circular_before_creating(
    store: &Store,
    origin: &Value,
    wait: &str,
    waited_for: &[Value],
) -> Outcome<Option<String>> {
    let origin_id = field(origin, "id").clone();
    let mut proposed: Vec<Value> = waited_for
        .iter()
        .map(|other| json!({ "itemId": NEW_ITEM, "dependsOnId": field(other, "id") }))
        .collect();
    match wait {
        "this_waits" => proposed.push(json!({ "itemId": origin_id, "dependsOnId": NEW_ITEM })),
        "created_waits" => proposed.push(json!({ "itemId": NEW_ITEM, "dependsOnId": origin_id })),
        _ => {}
    }
    store.read(|connection| {
        let mut graph: Vec<Value> = list_all_dependencies(connection)?
            .iter()
            .map(|edge| json!({ "itemId": edge.item_id, "dependsOnId": edge.depends_on_id }))
            .collect();
        graph.extend(proposed);
        let cycle = dag_rs::port::detect_cycle(Value::Array(graph)).map_err(refuse)?;
        let Value::Array(cycle) = cycle else {
            return Ok(None);
        };
        let mut looped: Vec<Value> = cycle[..cycle.len().saturating_sub(1)].to_vec();
        let from = looped.iter().position(|id| id == &origin_id).unwrap_or(0);
        looped.rotate_left(from);
        if let Some(head) = looped.first().cloned() {
            looped.push(head);
        }
        let mut keys = Vec::with_capacity(looped.len());
        for id in looped {
            if id == NEW_ITEM {
                keys.push(json!(NEW_ITEM));
                continue;
            }
            let key = crate::core::store::items::get_item(connection, id.as_str().unwrap_or(""))?
                .map_or_else(|| id.clone(), |item| field(&item, "key").clone());
            keys.push(key);
        }
        let path = dag_rs::port::format_cycle_path(Value::Array(keys)).map_err(refuse)?;
        let path = path.as_str().unwrap_or_default();
        Ok(Some(if wait == "this_waits" {
            circular_refusal(&text(origin, "key"), NEW_ITEM, path)
        } else {
            circular_refusal(
                NEW_ITEM,
                &waited_for
                    .iter()
                    .map(|other| text(other, "key"))
                    .collect::<Vec<_>>()
                    .join(", "),
                path,
            )
        }))
    })
}

/// `postModuleCreation(db, context, creation, { atCap })`: one run of the creation door's body.
pub fn post_module_creation(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    context: &ModuleRun<'_>,
    creation: &Value,
    at_cap: bool,
) -> Outcome<Value> {
    let Some(origin) = get_item(store, field(context.item, "id"))? else {
        return Ok(refused(format!(
            "{} no longer exists, so nothing can be created from it.",
            text(context.item, "key")
        )));
    };
    if !field(&origin, "trialAt").is_null() {
        return Ok(refused(trial_creation_refusal(&text(&origin, "key"))));
    }
    let wait = match creation.get("wait") {
        None => "none".to_owned(),
        Some(Value::String(wait)) if WAITS.contains(&wait.as_str()) => wait.clone(),
        Some(_) => return Ok(refused(creation_wait_refusal())),
    };
    let entries: Vec<Value> = field(creation, "dependsOn")
        .as_array()
        .cloned()
        .unwrap_or_default();

    store.begin()?;
    let outcome = creation_body(
        store, warn, context, &origin, creation, &wait, &entries, at_cap,
    );
    match outcome {
        Ok(answer) => {
            store.end(true)?;
            Ok(answer)
        }
        Err(Stop::Refused(reason)) => {
            store.end(false)?;
            Ok(refused(reason))
        }
        Err(Stop::Thrown(Thrown(error))) => {
            let _ = store.end(false);
            Ok(refused(format!("the item could not be written: {error}")))
        }
    }
}

/// What `postModuleCreation`'s transaction does.
#[allow(clippy::too_many_arguments)]
fn creation_body(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    context: &ModuleRun<'_>,
    origin: &Value,
    creation: &Value,
    wait: &str,
    entries: &[Value],
    at_cap: bool,
) -> Result<Value, Stop> {
    let origin_id = text(origin, "id");
    let project_id = field(origin, "projectId").clone();
    let key = field(creation, "idempotencyKey");

    // A repeat: the item the run made before, with only the edges it now names added.
    if let Some(before) = created_item_for(store, &origin_id, key)?
        && let Some(existing) = get_item(store, &before)?
    {
        let waited_for = resolve_depends_on(store, &project_id, entries)?;
        if field(&waited_for, "ok") != &Value::Bool(true) {
            return Ok(refused(text(&waited_for, "reason")));
        }
        let dependencies = field(&waited_for, "dependencies")
            .as_array()
            .cloned()
            .unwrap_or_default();
        if let Some(contradiction) = contradicts_wait(origin, wait, &dependencies) {
            return Ok(refused(contradiction));
        }
        let count = || -> Outcome<usize> { Ok(store.read(list_all_dependencies)?.len()) };
        let edges_before = count()?;
        let mut added = Vec::new();
        for other in &dependencies {
            let already = has_edge(store, &existing, field(other, "item"))?;
            if let Some(problem) =
                ensure_edge(store, &existing, field(other, "item"), field(other, "gate"))?
            {
                return Err(Stop::Refused(problem));
            }
            if !already {
                added.push(other.clone());
            }
        }
        if let Some(problem) = ensure_wait_edge(store, origin, &existing, wait)? {
            return Err(Stop::Refused(problem));
        }
        if count()? != edges_before {
            let now = store.now();
            let id = text(&existing, "id");
            store.write(|connection| {
                connection.execute(
                    "UPDATE items SET updated_at = ?1 WHERE items.id = ?2",
                    rusqlite::params![now, id],
                )?;
                Ok(())
            })?;
        }
        let warnings = gate_warnings(warn, &existing, &added)?;
        post_gate_warnings(store, &existing, &warnings)?;
        return Ok(with_warnings(
            json!({ "created": true, "key": field(&existing, "key"), "existing": true }),
            &warnings,
        ));
    }

    let made_by_this_run = match context.run_id {
        Some(run_id) => items_created_by_run(store, run_id)?,
        None => 0,
    };
    if at_cap || made_by_this_run >= MAX_CREATIONS_PER_RUN as i64 {
        return Ok(refused(creation_cap_refusal()));
    }
    let generation = item_generation(store, &origin_id)?;
    if generation >= MAX_ITEM_GENERATION {
        return Ok(refused(format!(
            "{} is generation {generation} — it is {generation} creations away from an item a person filed — and a run on a generation {MAX_ITEM_GENERATION} item cannot create another.",
            text(origin, "key")
        )));
    }

    let item_type = match resolve_type(store, &project_id, field(creation, "type"))? {
        Ok(found) => found,
        Err(problem) => return Ok(refused(problem)),
    };
    let waited_for = resolve_depends_on(store, &project_id, entries)?;
    if field(&waited_for, "ok") != &Value::Bool(true) {
        return Ok(refused(text(&waited_for, "reason")));
    }
    let dependencies = field(&waited_for, "dependencies")
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(contradiction) = contradicts_wait(origin, wait, &dependencies) {
        return Ok(refused(contradiction));
    }
    let items = field(&waited_for, "items")
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(circular) = circular_before_creating(store, origin, wait, &items)? {
        return Ok(refused(circular));
    }

    let mut handed = Map::new();
    handed.insert(
        "type".into(),
        json!({ "packSlug": item_type.pack_slug, "slug": item_type.slug }),
    );
    for key in ["title", "body", "spec"] {
        if let Some(value) = creation.get(key) {
            handed.insert(key.into(), value.clone());
        }
    }
    handed.insert(
        "depends_on".into(),
        Value::Array(
            dependencies
                .iter()
                .filter(|other| {
                    !(wait == "created_waits"
                        && field(field(other, "item"), "id") == field(origin, "id"))
                })
                .map(|other| as_entry(field(other, "item"), field(other, "gate")))
                .collect(),
        ),
    );
    for key in ["parent", "pipeline", "repository", "existingBranch"] {
        if let Some(value) = creation.get(key) {
            handed.insert(key.into(), value.clone());
        }
    }
    handed.insert(
        "fallbackWorkspaceId".into(),
        field(origin, "workspaceId").clone(),
    );
    handed.insert("createdBy".into(), field(origin, "createdBy").clone());
    let applied = apply_new_item(
        store,
        warn,
        &project_id,
        &Value::Object(handed),
        None,
        &json!({}),
    )?;
    if field(&applied, "ok") != &Value::Bool(true) {
        return Err(Stop::Refused(text(&applied, "reason")));
    }
    let Some(item) = field(&applied, "created")
        .as_array()
        .and_then(|created| created.first())
        .cloned()
    else {
        return Err(Stop::Refused("nothing was created.".to_owned()));
    };
    if let Some(unheld) = ensure_wait_edge(store, origin, &item, wait)? {
        return Err(Stop::Refused(unheld));
    }

    // `recordItemOrigin`.
    let now = store.now();
    let item_id = text(&item, "id");
    store.write(|connection| {
        connection.execute(
            "INSERT INTO item_origins (item_id, origin_item_id, run_id, module_id, idempotency_key, generation, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params_from_iter([
                bound(&item_id),
                bound(&origin_id),
                context.run_id.map_or(rusqlite::types::Value::Null, bound),
                bound(context.module_id),
                bind(key),
                rusqlite::types::Value::Integer(generation + 1),
                rusqlite::types::Value::Integer(now),
            ]),
        )?;
        Ok(())
    })?;
    let origin_key = text(origin, "key");
    let item_key = text(&item, "key");
    comments::post_comment(
        store,
        &json!({
            "itemId": origin_id,
            "author": { "type": "engine" },
            "body": format!(
                "**{}** (module) created {item_key}: {}{}",
                context.module_name,
                text(&item, "title"),
                if wait == "this_waits" { format!("\n\n{origin_key} now waits for {item_key}.") } else { String::new() }
            ),
            "runId": context.run_id,
            "parseBodyMentions": false,
        }),
    )?;
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "body": format!(
                "Created by **{}** (module) from its run on {origin_key}.{}",
                context.module_name,
                if wait == "created_waits" { format!(" It waits for {origin_key}.") } else { String::new() }
            ),
            "runId": context.run_id,
            "parseBodyMentions": false,
        }),
    )?;
    let warnings: Vec<String> = field(&applied, "warnings")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|warning| warning.as_str().map(str::to_owned))
        .collect();
    Ok(with_warnings(
        json!({ "created": true, "key": item_key, "existing": false }),
        &warnings,
    ))
}

/// `local.createItemFromModule(request)`: through the creation door, here.
pub async fn create_item_from_module_here(
    store: &Store,
    checker: Option<&EntryChecker>,
    context: &ModuleRun<'_>,
    creation: &Value,
    at_cap: bool,
) -> Outcome<Value> {
    let warn = |item: &Value, dependency: &Value, step: &str| {
        crate::pack::reached_gate_warning(store, item, dependency, step)
    };
    with_creation_checks(checker, || {
        post_module_creation(store, &warn, context, creation, at_cap)
    })
    .await
}

/// `record.createItemFromModule(request)` as the device record routes it (`recordOwning`): the
/// organisation's record where it owns the item the module ran on, this database otherwise.
pub async fn create_item_from_module(
    store: &Store,
    checker: Option<&EntryChecker>,
    context: &ModuleRun<'_>,
    creation: &Value,
    at_cap: bool,
) -> Outcome<Value> {
    let item_id = text(context.item, "id");
    if let Some(record) = crate::core::record::device_record::installed()
        && record.the_record_owns(&item_id)
    {
        let request = json!({
            "module": { "id": context.module_id, "name": context.module_name },
            "item": context.item,
            "runId": context.run_id,
            "creation": creation,
            "atCap": at_cap,
        });
        return record.create_item_from_module(&request).await;
    }
    create_item_from_module_here(store, checker, context, creation, at_cap).await
}
