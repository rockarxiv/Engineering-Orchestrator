//! Changing what an existing item waits for (`roles/itemDependencies.ts`, EO-600, EO-777,
//! EO-780): the change judged whole before anything is written, then written in one transaction
//! with the one engine comment that says what changed and who asked (invariant 4), and the gate
//! warnings a `reached` rule is written despite. `item_deps` is written here as
//! `db/repos/itemDepsRepo.ts` writes it — `addDependency` refuses an edge that would close a
//! loop, as a throw, since a judged change never asks for one.
//!
//! Whether a `reached` rule releases an item onto an empty branch is the developer pack's
//! judgement (`reachedGateWarning`, `packs/developer/workspace/stackGateWarning.ts`), asked
//! through [`ReachedGateWarning`]; the recording answers it from a table of the questions the
//! TypeScript asked.
//!
//! The TypeScript posts the change's comment inside the change's transaction, through the
//! transaction's own handle, so no listener hears it; here it is posted with the store's
//! announcements held, to the same effect. One departure: the store posts every comment in a
//! transaction of its own, so the comment follows the commit rather than sharing it; nothing
//! between the two can refuse.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, first, js, marks};
use crate::core::store::{Outcome, Store, comments, refuse, transitions};

use super::guards::refuse_if_untouchable;
use super::item_create::{get_item_by_key, item_on};
use super::item_dependencies::{asks_for_dependency_change, judge_gate};
use super::reads::get_item;
use super::{field, same, template, text};

/// `reachedGateWarning(db, item, dependency, stepId)`: what writing a `reached` edge from `item`
/// to `dependency` at `stepId` is done despite, or `None`.
pub type ReachedGateWarning<'a> = &'a dyn Fn(&Value, &Value, &str) -> Outcome<Option<String>>;

/// `DEPENDENCY_WAITS`.
const WAITS: [&str; 3] = ["finished", "reached", "none"];

/// One `item_deps` row as `toDomain` reads it: a rule this build has no word for is `finished`,
/// and a step only on a `reached` edge.
#[derive(Debug, Clone)]
pub(crate) struct Edge {
    pub item_id: Value,
    pub depends_on_id: Value,
    pub wait: String,
    pub wait_step_id: Value,
}

impl Edge {
    fn of(row: &[Sql]) -> Self {
        let wait = template(Some(&js(&row[2])));
        let wait = if WAITS.contains(&wait.as_str()) {
            wait
        } else {
            "finished".to_owned()
        };
        let wait_step_id = if wait == "reached" {
            js(&row[3])
        } else {
            Value::Null
        };
        Self {
            item_id: js(&row[0]),
            depends_on_id: js(&row[1]),
            wait,
            wait_step_id,
        }
    }

    /// The edge as the cycle check reads one.
    fn pair(&self) -> Value {
        json!({ "itemId": self.item_id, "dependsOnId": self.depends_on_id })
    }

    /// `gateOfEdge(edge)`: the rule, in the shape a change writes it.
    fn gate(&self) -> Value {
        if self.wait == "reached" && !self.wait_step_id.is_null() {
            return json!({ "wait": "reached", "stepId": self.wait_step_id });
        }
        if self.wait == "none" {
            json!({ "wait": "none" })
        } else {
            json!({ "wait": "finished" })
        }
    }
}

/// `listDependencies(db, itemId)`.
pub(crate) fn list_dependencies(
    connection: &Connection,
    item_id: &Value,
) -> rusqlite::Result<Vec<Edge>> {
    Ok(all(
        connection,
        "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps WHERE item_deps.item_id = ?1",
        &[bind(item_id)],
    )?
    .iter()
    .map(|row| Edge::of(row))
    .collect())
}

/// `listAllDependencies(db)`.
pub(crate) fn list_all_dependencies(connection: &Connection) -> rusqlite::Result<Vec<Edge>> {
    Ok(all(
        connection,
        "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps",
        &[],
    )?
    .iter()
    .map(|row| Edge::of(row))
    .collect())
}

/// A gate's `wait` and the step it names, as a row stores them.
fn gate_columns(gate: &Value) -> (Value, Value) {
    let wait = field(gate, "wait").cloned().unwrap_or(Value::Null);
    let step = if text(gate, "wait") == Some("reached") {
        field(gate, "stepId").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    (wait, step)
}

/// `addDependency(db, itemId, dependsOnId, gate)`: the edge, or the throw for one that would close
/// a loop (E-01: a cycle is never persisted).
pub(crate) fn add_dependency(
    connection: &Connection,
    item_id: &Value,
    depends_on_id: &Value,
    gate: &Value,
) -> rusqlite::Result<()> {
    let existing: Vec<Value> = list_all_dependencies(connection)?
        .iter()
        .map(Edge::pair)
        .collect();
    let candidate = json!({ "itemId": item_id, "dependsOnId": depends_on_id });
    if dag_rs::port::would_create_cycle(Value::Array(existing.clone()), candidate.clone())
        .map_err(refuse)?
    {
        let mut every = existing;
        every.push(candidate);
        let cycle = dag_rs::port::detect_cycle(Value::Array(every)).map_err(refuse)?;
        let path = if cycle.is_array() {
            template(Some(
                &dag_rs::port::format_cycle_path(cycle).map_err(refuse)?,
            ))
        } else {
            "(unknown)".to_owned()
        };
        return Err(refuse(format!(
            "addDependency: would create a cycle: {path}"
        )));
    }
    let (wait, step) = gate_columns(gate);
    connection.execute(
        "INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params_from_iter([bind(item_id), bind(depends_on_id), bind(&wait), bind(&step)]),
    )?;
    Ok(())
}

/// `sameGate(a, b)`.
fn same_gate(a: &Value, b: &Value) -> bool {
    same(field(a, "wait"), field(b, "wait"))
        && (text(a, "wait") != Some("reached")
            || (text(b, "wait") == Some("reached") && same(field(a, "stepId"), field(b, "stepId"))))
}

/// `formatCyclePath(cycle.map((id) => getItem(db, id)?.key ?? id))`.
fn readable_cycle(connection: &Connection, cycle: &[Value]) -> rusqlite::Result<String> {
    let mut keys = Vec::with_capacity(cycle.len());
    for id in cycle {
        let key = item_on(connection, &template(Some(id)))?
            .and_then(|item| field(&item, "key").cloned())
            .unwrap_or_else(|| id.clone());
        keys.push(key);
    }
    Ok(template(Some(
        &dag_rs::port::format_cycle_path(Value::Array(keys)).map_err(refuse)?,
    )))
}

/// `circularRefusal(waiting, waitedFor, path)`.
pub fn circular_refusal(waiting: &str, waited_for: &str, path: &str) -> String {
    format!(
        "{waiting} cannot wait for {waited_for} — that would make the dependencies circular: {path}."
    )
}

/// `freedSentence(itemKey)`.
pub fn freed_sentence(item_key: &str) -> String {
    format!("Nothing {item_key} waits for is still open, so it can be picked up on the next tick.")
}

/// `dependencyChangeHeader(itemKey, by, why)`.
pub fn dependency_change_header(item_key: &str, by: &str, why: Option<&str>) -> String {
    match why {
        None => format!("What {item_key} waits for was changed by {by}."),
        Some(why) => format!("Reordered from a conversation by {by}: {why}"),
    }
}

/// `warningLine(warning)`.
pub fn warning_line(warning: &str) -> String {
    format!("Warning: {warning}")
}

/// `dependencyOnItem(entry)`: a reference and the rule asked for (`@eo/core`'s
/// `dependencyGates.ts`).
pub(crate) fn dependency_on_item(entry: &Value) -> (Value, Value) {
    match entry {
        Value::String(_) => (entry.clone(), json!({ "wait": "finished", "step": null })),
        _ => (
            field(entry, "item").cloned().unwrap_or(Value::Null),
            json!({
                "wait": field(entry, "wait").cloned().unwrap_or(Value::Null),
                "step": field(entry, "step").filter(|step| !step.is_null()).cloned().unwrap_or(Value::Null),
            }),
        ),
    }
}

/// `UUID.test(value)`.
fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// `itemNamed(db, reference)`: by id where it is a UUID, else by key upper-cased.
fn item_named(store: &Store, reference: &str) -> Outcome<Option<Value>> {
    let wanted = crate::ported::js_trim(reference);
    if is_uuid(wanted) {
        return get_item(store, wanted);
    }
    get_item_by_key(store, &wanted.to_uppercase())
}

/// An ordered map by item id, as a `Map` is: a later `set` replaces the value in place.
struct ById(Vec<(Value, Value)>);

impl ById {
    fn get(&self, id: &Value) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, value)| value)
    }

    fn has(&self, id: &Value) -> bool {
        self.get(id).is_some()
    }

    fn set(&mut self, id: Value, value: Value) {
        match self.0.iter_mut().find(|(key, _)| *key == id) {
            Some((_, held)) => *held = value,
            None => self.0.push((id, value)),
        }
    }

    fn values(&self) -> Vec<Value> {
        self.0.iter().map(|(_, value)| value.clone()).collect()
    }
}

fn refusal(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

fn key_of(item: &Value) -> String {
    template(field(item, "key"))
}

fn id_of(item: &Value) -> Value {
    field(item, "id").cloned().unwrap_or(Value::Null)
}

fn entries<'a>(request: &'a Value, key: &str) -> &'a [Value] {
    field(request, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `judgeDependencyChange(db, item, request)`: `{ ok: true, plan }`, or `{ ok: false, reason }`
/// naming the items by key. Nothing is written.
pub fn judge_dependency_change(store: &Store, item: &Value, request: &Value) -> Outcome<Value> {
    if !asks_for_dependency_change(request) {
        return Ok(
            json!({ "ok": true, "plan": { "item": item, "add": [], "remove": [], "update": [] } }),
        );
    }
    if let Some(refused) = refuse_if_untouchable(store, item, "content")? {
        return Ok(refusal(refused));
    }
    let item_key = key_of(item);
    let named = |reference: &Value| -> Outcome<Result<Value, String>> {
        let reference = template(Some(reference));
        let Some(other) = item_named(store, &reference)? else {
            return Ok(Err(format!(
                "There is no ticket {}.",
                crate::ported::js_trim(&reference)
            )));
        };
        if same(field(&other, "id"), field(item, "id")) {
            return Ok(Err(format!("{item_key} cannot depend on itself.")));
        }
        if !same(field(&other, "projectId"), field(item, "projectId")) {
            return Ok(Err(format!(
                "{} is on a different project from {item_key}.",
                key_of(&other)
            )));
        }
        Ok(Ok(other))
    };

    let mut removed = ById(Vec::new());
    for reference in entries(request, "remove") {
        match named(reference)? {
            Err(reason) => return Ok(refusal(reason)),
            Ok(other) => removed.set(id_of(&other), other),
        }
    }

    let gated = |list: &[Value]| -> Outcome<Result<Vec<Value>, String>> {
        let mut found = ById(Vec::new());
        for entry in list {
            let (reference, gate) = dependency_on_item(entry);
            let other = match named(&reference)? {
                Err(reason) => return Ok(Err(reason)),
                Ok(other) => other,
            };
            let pipeline = if field(&other, "stepId").is_none_or(Value::is_null) {
                Value::Null
            } else {
                field(&other, "pipelineId").cloned().unwrap_or(Value::Null)
            };
            let judged = judge_gate(
                store,
                &json!({ "label": key_of(&other), "pipelineId": pipeline }),
                &gate,
            )?;
            if field(&judged, "ok") != Some(&Value::Bool(true)) {
                return Ok(Err(template(field(&judged, "reason"))));
            }
            let judged_gate = field(&judged, "gate").cloned().unwrap_or(Value::Null);
            if let Some(earlier) = found.get(&id_of(&other))
                && !same_gate(field(earlier, "gate").unwrap_or(&Value::Null), &judged_gate)
            {
                return Ok(Err(format!(
                    "{} is named twice with two different rules, so it is not clear what {item_key} should wait for.",
                    key_of(&other)
                )));
            }
            found.set(id_of(&other), json!({ "item": other, "gate": judged_gate }));
        }
        Ok(Ok(found.values()))
    };
    let add = match gated(entries(request, "add"))? {
        Err(reason) => return Ok(refusal(reason)),
        Ok(edges) => edges,
    };
    let update = match gated(entries(request, "update"))? {
        Err(reason) => return Ok(refusal(reason)),
        Ok(edges) => edges,
    };
    let edge_id = |edge: &Value| field(edge, "item").map(id_of).unwrap_or(Value::Null);
    let edge_key = |edge: &Value| field(edge, "item").map(key_of).unwrap_or_default();

    if let Some(both) = add.iter().find(|edge| removed.has(&edge_id(edge))) {
        return Ok(refusal(format!(
            "{} is named both to add and to remove, so it is not clear whether {item_key} should wait for it.",
            edge_key(both)
        )));
    }
    if let Some(both) = update.iter().find(|edge| removed.has(&edge_id(edge))) {
        return Ok(refusal(format!(
            "{} is named both to change and to remove, so it is not clear whether {item_key} should wait for it.",
            edge_key(both)
        )));
    }
    if let Some(both) = update.iter().find(|edge| {
        add.iter()
            .any(|candidate| edge_id(candidate) == edge_id(edge))
    }) {
        return Ok(refusal(format!(
            "{} is named both to add and to change; name it once — to add if {item_key} does not wait for it yet, to change if it does.",
            edge_key(both)
        )));
    }

    let item_id = id_of(item);
    let existing = store.read(|connection| list_dependencies(connection, &item_id))?;
    let existing_for = |id: &Value| existing.iter().find(|edge| edge.depends_on_id == *id);
    if let Some(absent) = removed
        .values()
        .iter()
        .find(|other| existing_for(&id_of(other)).is_none())
    {
        return Ok(refusal(format!(
            "{item_key} does not wait for {}, so there is nothing to remove.",
            key_of(absent)
        )));
    }
    if let Some(already) = add
        .iter()
        .find(|edge| existing_for(&edge_id(edge)).is_some())
    {
        return Ok(refusal(format!(
            "{item_key} already waits for {}. To change the rule it waits by, name it in updateDependsOn instead.",
            edge_key(already)
        )));
    }
    if let Some(missing) = update
        .iter()
        .find(|edge| existing_for(&edge_id(edge)).is_none())
    {
        return Ok(refusal(format!(
            "{item_key} does not wait for {}, so there is no rule to change. Add it with addDependsOn instead.",
            edge_key(missing)
        )));
    }
    let changed: Vec<Value> = update
        .iter()
        .filter_map(|edge| {
            let before = existing_for(&edge_id(edge))?.gate();
            let gate = field(edge, "gate").cloned().unwrap_or(Value::Null);
            (!same_gate(&before, &gate)).then(|| {
                json!({ "item": field(edge, "item").cloned().unwrap_or(Value::Null), "gate": gate, "before": before })
            })
        })
        .collect();

    let cycle_refusal = store.read(|connection| {
        let mut graph: Vec<Value> = list_all_dependencies(connection)?
            .iter()
            .filter(|edge| !(edge.item_id == item_id && removed.has(&edge.depends_on_id)))
            .map(Edge::pair)
            .collect();
        for edge in &add {
            graph.push(json!({ "itemId": item_id, "dependsOnId": edge_id(edge) }));
            if let Value::Array(cycle) =
                dag_rs::port::detect_cycle(Value::Array(graph.clone())).map_err(refuse)?
            {
                let path = readable_cycle(connection, &cycle)?;
                return Ok(Some(circular_refusal(&item_key, &edge_key(edge), &path)));
            }
        }
        Ok(None)
    })?;
    if let Some(reason) = cycle_refusal {
        return Ok(refusal(reason));
    }
    Ok(json!({
        "ok": true,
        "plan": { "item": item, "add": add, "remove": removed.values(), "update": changed },
    }))
}

/// `finishedItemIds(db, items)`: those on a step their own version calls terminal (the live row's
/// answer for an item on the current version).
fn finished_item_ids(
    connection: &Connection,
    items: &[Value],
) -> rusqlite::Result<HashSet<String>> {
    let live_terminal: Vec<Value> = all(
        connection,
        "SELECT id FROM pipeline_steps WHERE pipeline_steps.is_terminal = 1",
        &[],
    )?
    .iter()
    .map(|row| js(&row[0]))
    .collect();
    let mut graphs: HashMap<String, Option<transitions::Bound>> = HashMap::new();
    let mut finished = HashSet::new();
    for item in items {
        let step = field(item, "stepId").cloned().unwrap_or(Value::Null);
        if step.is_null() {
            continue;
        }
        let mut own: Option<bool> = None;
        if let Some(Value::String(version)) = field(item, "pipelineVersionId") {
            if !graphs.contains_key(version) {
                let pipeline = field(item, "pipelineId").map_or(Sql::Null, bind);
                let graph =
                    transitions::bound_graph(connection, &pipeline, &Sql::Text(version.clone()))?;
                graphs.insert(version.clone(), graph);
            }
            own = graphs
                .get(version)
                .and_then(Option::as_ref)
                .and_then(|(_, steps)| {
                    steps
                        .iter()
                        .find(|candidate| same(candidate.get("id"), Some(&step)))
                })
                .map(|found| {
                    crate::ported::js::truthy(found.get("isTerminal").unwrap_or(&Value::Null))
                });
        }
        if own.unwrap_or_else(|| live_terminal.iter().any(|id| same(Some(id), Some(&step)))) {
            finished.insert(template(field(item, "id")));
        }
    }
    Ok(finished)
}

/// `gateArrivals(db, edges)`: for each `reached` edge's dependency, the gate steps it has stood on
/// — arrived at, left, or is on now.
fn gate_arrivals(connection: &Connection, edges: &[Edge]) -> rusqlite::Result<Vec<(Value, Value)>> {
    let mut gates: Vec<(Value, Value)> = Vec::new();
    for edge in edges {
        if edge.wait == "reached" && !edge.wait_step_id.is_null() {
            gates.push((edge.depends_on_id.clone(), edge.wait_step_id.clone()));
        }
    }
    if gates.is_empty() {
        return Ok(Vec::new());
    }
    let mut arrivals: Vec<(Value, Value)> = Vec::new();
    let mut note = |item: &Value, step: &Value| {
        if step.is_null() || !gates.iter().any(|(id, at)| id == item && at == step) {
            return;
        }
        if !arrivals.iter().any(|(id, at)| id == item && at == step) {
            arrivals.push((item.clone(), step.clone()));
        }
    };
    let mut dependencies: Vec<Value> = Vec::new();
    let mut steps: Vec<Value> = Vec::new();
    for (id, step) in &gates {
        if !dependencies.contains(id) {
            dependencies.push(id.clone());
        }
        if !steps.contains(step) {
            steps.push(step.clone());
        }
    }
    let mut parameters: Vec<Sql> = dependencies.iter().map(bind).collect();
    parameters.extend(steps.iter().map(bind));
    let (d, s) = (dependencies.len(), steps.len());
    for row in all(
        connection,
        &format!(
            "SELECT item_id, to_step_id, from_step_id FROM transitions WHERE (transitions.item_id IN {} AND (transitions.to_step_id IN {} OR transitions.from_step_id IN {}))",
            marks(1, d),
            marks(d + 1, s),
            marks(d + 1, s)
        ),
        &parameters,
    )? {
        note(&js(&row[0]), &js(&row[1]));
        note(&js(&row[0]), &js(&row[2]));
    }
    for row in all(
        connection,
        &format!(
            "SELECT id, step_id FROM items WHERE items.id IN {}",
            marks(1, d)
        ),
        &dependencies.iter().map(bind).collect::<Vec<_>>(),
    )? {
        note(&js(&row[0]), &js(&row[1]));
    }
    Ok(arrivals)
}

/// `listItemsByIds(db, ids)`.
fn list_items_by_ids(connection: &Connection, ids: &[Value]) -> rusqlite::Result<Vec<Value>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for row in all(
        connection,
        &format!(
            "SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id IN {}",
            marks(1, ids.len())
        ),
        &ids.iter().map(bind).collect::<Vec<_>>(),
    )? {
        if let Some(item) = item_on(connection, &template(Some(&js(&row[0]))))? {
            items.push(item);
        }
    }
    Ok(items)
}

/// `openDependencies(db, itemId)`: what the item still waits for that holds it (EO-776).
fn open_dependencies(connection: &Connection, item_id: &Value) -> rusqlite::Result<Vec<Value>> {
    let edges = list_dependencies(connection, item_id)?;
    let dependencies = list_items_by_ids(
        connection,
        &edges
            .iter()
            .map(|edge| edge.depends_on_id.clone())
            .collect::<Vec<_>>(),
    )?;
    let finished = finished_item_ids(connection, &dependencies)?;
    let arrivals = gate_arrivals(connection, &edges)?;
    let holding: Vec<&Value> = edges
        .iter()
        .filter(|edge| edge.wait != "none")
        .filter(|edge| {
            !(edge.wait == "reached"
                && !edge.wait_step_id.is_null()
                && arrivals
                    .iter()
                    .any(|(id, step)| *id == edge.depends_on_id && *step == edge.wait_step_id))
        })
        .map(|edge| &edge.depends_on_id)
        .collect();
    Ok(dependencies
        .into_iter()
        .filter(|dependency| {
            !finished.contains(&template(field(dependency, "id")))
                && holding.contains(&field(dependency, "id").unwrap_or(&Value::Null))
        })
        .collect())
}

/// `gateWords(db, dependency, gate)`: "waits for EO-14 (Title) to reach Review".
fn gate_words(
    connection: &Connection,
    dependency: &Value,
    gate: &Value,
) -> rusqlite::Result<String> {
    let wait = text(gate, "wait").unwrap_or_default();
    let step_name = if wait == "reached" {
        first(
            connection,
            "SELECT name FROM pipeline_steps WHERE pipeline_steps.id = ?1",
            &[bind(field(gate, "stepId").unwrap_or(&Value::Null))],
        )?
        .map(|row| template(Some(&js(&row[0]))))
    } else {
        None
    };
    let named = format!(
        "{} ({})",
        key_of(dependency),
        template(field(dependency, "title"))
    );
    Ok(match wait {
        "none" => format!("links to {named} without waiting for it"),
        "reached" => format!(
            "waits for {named} to reach {}",
            step_name
                .as_deref()
                .unwrap_or("a step that no longer exists")
        ),
        _ => format!("waits for {named} to finish"),
    })
}

/// The item at an edge's other end.
fn edge_item(edge: &Value) -> &Value {
    field(edge, "item").unwrap_or(&Value::Null)
}

/// `dependencyChangeLines(db, item, plan, freed)`.
fn dependency_change_lines(
    connection: &Connection,
    item: &Value,
    plan: &Value,
    freed: bool,
) -> rusqlite::Result<Vec<String>> {
    let named = |items: &[&Value]| {
        items
            .iter()
            .map(|other| format!("{} ({})", key_of(other), template(field(other, "title"))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let empty = Value::Null;
    let add = entries(plan, "add");
    let mut lines = Vec::new();
    let finishing: Vec<&Value> = add
        .iter()
        .filter(|edge| field(edge, "gate").and_then(|gate| text(gate, "wait")) == Some("finished"))
        .map(edge_item)
        .collect();
    if !finishing.is_empty() {
        lines.push(format!("Now waits for: {}", named(&finishing)));
    }
    for edge in add
        .iter()
        .filter(|edge| field(edge, "gate").and_then(|gate| text(gate, "wait")) != Some("finished"))
    {
        lines.push(format!(
            "Now {}.",
            gate_words(
                connection,
                edge_item(edge),
                field(edge, "gate").unwrap_or(&empty)
            )?
        ));
    }
    for edge in entries(plan, "update") {
        lines.push(format!(
            "Now {} — before, it {}.",
            gate_words(
                connection,
                edge_item(edge),
                field(edge, "gate").unwrap_or(&empty)
            )?,
            gate_words(
                connection,
                edge_item(edge),
                field(edge, "before").unwrap_or(&empty)
            )?
        ));
    }
    let removed: Vec<&Value> = entries(plan, "remove").iter().collect();
    if !removed.is_empty() {
        lines.push(format!("No longer waits for: {}", named(&removed)));
    }
    if freed {
        lines.push(String::new());
        lines.push(freed_sentence(&key_of(item)));
    }
    Ok(lines)
}

/// `gateWarnings(db, item, edges)`: what each `reached` edge from `item` is written despite.
pub fn gate_warnings(
    warn: ReachedGateWarning<'_>,
    item: &Value,
    edges: &[Value],
) -> Outcome<Vec<String>> {
    let mut warnings = Vec::new();
    for edge in edges {
        let gate = field(edge, "gate").unwrap_or(&Value::Null);
        if text(gate, "wait") != Some("reached") {
            continue;
        }
        let dependency = field(edge, "item").unwrap_or(&Value::Null);
        if let Some(warning) = warn(item, dependency, &template(field(gate, "stepId")))? {
            warnings.push(warning);
        }
    }
    Ok(warnings)
}

/// `postGateWarnings(db, item, warnings)`: the engine note a creation door leaves on an item it
/// wrote edges for despite them; nothing where there are none.
pub fn post_gate_warnings(store: &Store, item: &Value, warnings: &[String]) -> Outcome<()> {
    if warnings.is_empty() {
        return Ok(());
    }
    let mut body = vec![
        format!(
            "{} was filed waiting by a rule worth a second look.",
            key_of(item)
        ),
        String::new(),
    ];
    body.extend(warnings.iter().map(|warning| warning_line(warning)));
    comments::post_comment(
        store,
        &json!({
            "itemId": id_of(item),
            "author": { "type": "engine" },
            "kind": "note",
            "parseBodyMentions": false,
            "body": body.join("\n"),
        }),
    )?;
    Ok(())
}

/// `applyDependencyChange(db, plan, header)`: the plan written in one transaction — removals,
/// additions (a loop throws and nothing is written), new rules, the item touched — then the
/// comment saying what it did and who asked.
pub fn apply_dependency_change(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    plan: &Value,
    header: &str,
) -> Outcome<Value> {
    let item = field(plan, "item").cloned().unwrap_or(Value::Null);
    let item_id = id_of(&item);
    let now = store.now();
    let (open, freed, lines) = store.write(|transaction| {
        let before = open_dependencies(transaction, &item_id)?;
        for other in entries(plan, "remove") {
            transaction.execute(
                "DELETE FROM item_deps WHERE (item_deps.item_id = ?1 AND item_deps.depends_on_id = ?2)",
                rusqlite::params_from_iter([bind(&item_id), bind(&id_of(other))]),
            )?;
        }
        for edge in entries(plan, "add") {
            let other = field(edge, "item").map(id_of).unwrap_or(Value::Null);
            add_dependency(transaction, &item_id, &other, field(edge, "gate").unwrap_or(&Value::Null))?;
        }
        for edge in entries(plan, "update") {
            let other = field(edge, "item").map(id_of).unwrap_or(Value::Null);
            let (wait, step) = gate_columns(field(edge, "gate").unwrap_or(&Value::Null));
            transaction.execute(
                "UPDATE item_deps SET wait = ?1, wait_step_id = ?2 WHERE (item_deps.item_id = ?3 AND item_deps.depends_on_id = ?4)",
                rusqlite::params_from_iter([bind(&wait), bind(&step), bind(&item_id), bind(&other)]),
            )?;
        }
        // The edges travel with the item to every replica (EO-434), so the item has changed.
        transaction.execute(
            "UPDATE items SET updated_at = ?1 WHERE items.id = ?2",
            rusqlite::params_from_iter([Sql::Integer(now), bind(&item_id)]),
        )?;
        if item_on(transaction, &template(Some(&item_id)))?.is_none() {
            return Err(refuse(format!("no item {} to update", template(Some(&item_id)))));
        }
        let open = open_dependencies(transaction, &item_id)?;
        let freed = (!entries(plan, "remove").is_empty() || !entries(plan, "update").is_empty())
            && !before.is_empty()
            && open.is_empty();
        let lines = dependency_change_lines(transaction, &item, plan, freed)?;
        Ok((open, freed, lines))
    })?;
    let mut edges = entries(plan, "add").to_vec();
    edges.extend(entries(plan, "update").iter().cloned());
    let warnings = gate_warnings(warn, &item, &edges)?;
    let mut body = vec![header.to_owned(), String::new()];
    body.extend(lines);
    if !warnings.is_empty() {
        body.push(String::new());
        body.extend(warnings.iter().map(|warning| warning_line(warning)));
    }
    // Posted, in the TypeScript, through the transaction's own handle, which no listener is
    // registered on: the comment is written and announced to nobody.
    let comment = store.hold(|| {
        comments::post_comment(
            store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "decision",
                "parseBodyMentions": false,
                "body": body.join("\n"),
            }),
        )
    })?;
    let now_item = get_item(store, &template(Some(&item_id)))?.unwrap_or_else(|| item.clone());
    Ok(json!({
        "item": now_item,
        "added": entries(plan, "add"),
        "removed": entries(plan, "remove"),
        "updated": entries(plan, "update"),
        "open": open,
        "freed": freed,
        "warnings": warnings,
        "comment": comment,
    }))
}

/// `changeItemDependencies(db, item, request, header)`: judged and written, or why not; `applied`
/// is null for a request that changes nothing.
pub fn change_item_dependencies(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    item: &Value,
    request: &Value,
    header: &str,
) -> Outcome<Value> {
    let judged = judge_dependency_change(store, item, request)?;
    if field(&judged, "ok") != Some(&Value::Bool(true)) {
        return Ok(judged);
    }
    let plan = field(&judged, "plan").cloned().unwrap_or(Value::Null);
    if ["add", "remove", "update"]
        .iter()
        .all(|key| entries(&plan, key).is_empty())
    {
        return Ok(json!({ "ok": true, "applied": null }));
    }
    let applied = apply_dependency_change(store, warn, &plan, header)?;
    Ok(json!({ "ok": true, "applied": applied }))
}

/// `changeDependenciesOf(db, itemId, request, by, why)`: a change asked for by an item's id and a
/// person's name, as a record is asked it.
pub fn change_dependencies_of(
    store: &Store,
    warn: ReachedGateWarning<'_>,
    item_id: &str,
    request: &Value,
    by: &str,
    why: Option<&str>,
) -> Outcome<Value> {
    let Some(item) = get_item(store, item_id)? else {
        return Ok(refusal("That ticket no longer exists.".to_owned()));
    };
    let header = dependency_change_header(&key_of(&item), by, why);
    change_item_dependencies(store, warn, &item, request, &header)
}

/// `summariseDependencyChange(applied)`: what a written change did, by key.
pub fn summarise_dependency_change(applied: &Value) -> Value {
    let keys = |list: &[Value], nested: bool| -> Vec<Value> {
        list.iter()
            .map(|entry| {
                let item = if nested {
                    field(entry, "item")
                } else {
                    Some(entry)
                };
                item.and_then(|item| field(item, "key"))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect()
    };
    let mut summary = serde_json::Map::new();
    summary.insert(
        "added".into(),
        Value::Array(keys(entries(applied, "added"), true)),
    );
    summary.insert(
        "removed".into(),
        Value::Array(keys(entries(applied, "removed"), false)),
    );
    let updated = entries(applied, "updated");
    if !updated.is_empty() {
        summary.insert("updated".into(), Value::Array(keys(updated, true)));
    }
    summary.insert(
        "stillWaitsFor".into(),
        Value::Array(keys(entries(applied, "open"), false)),
    );
    summary.insert(
        "freed".into(),
        field(applied, "freed").cloned().unwrap_or(Value::Null),
    );
    let warnings = entries(applied, "warnings");
    if !warnings.is_empty() {
        summary.insert("warnings".into(), Value::Array(warnings.to_vec()));
    }
    Value::Object(summary)
}

/// `addEdge(db, item, dependsOn, gate)`: the edge, or the sentence refusing it for a loop, in keys.
pub fn add_edge(
    store: &Store,
    item: &Value,
    depends_on: &Value,
    gate: &Value,
) -> Outcome<Option<String>> {
    let (item_id, other_id) = (id_of(item), id_of(depends_on));
    if store
        .write(|transaction| add_dependency(transaction, &item_id, &other_id, gate))
        .is_ok()
    {
        return Ok(None);
    }
    let readable = store.read(|connection| {
        let mut graph: Vec<Value> = list_all_dependencies(connection)?
            .iter()
            .map(Edge::pair)
            .collect();
        graph.push(json!({ "itemId": item_id, "dependsOnId": other_id }));
        match dag_rs::port::detect_cycle(Value::Array(graph)).map_err(refuse)? {
            Value::Array(cycle) => readable_cycle(connection, &cycle).map(Some),
            _ => Ok(None),
        }
    })?;
    let readable =
        readable.unwrap_or_else(|| format!("{} and {}", key_of(item), key_of(depends_on)));
    Ok(Some(circular_refusal(
        &key_of(item),
        &key_of(depends_on),
        &readable,
    )))
}
