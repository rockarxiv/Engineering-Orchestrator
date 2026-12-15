//! Pipeline versions, as an item binding to one on entry reads them (EO-327):
//! `ensureCurrentVersion` and `versionForArrival` (`db/repos/pipelineVersionsRepo.ts`), and the
//! `PipelineGraphSnapshotSchema` parse a version filed for a never-versioned pipeline needs.
//!
//! The one copy (F1b): `ported/pipelines_writes.rs` (`pipelines:*`' writes) kept a private copy
//! of its own until the flip, and now files its versions through these, so a job's firing, a
//! move's entry and a pipeline save file a version exactly alike.

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::ported::js;

/// `DEFAULT_WATCH_GIVE_UP_HOURS`.
const DEFAULT_WATCH_GIVE_UP_HOURS: i64 = 168;
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// What a write here fails with: SQLite's errors, and the handler's own throws.
type Fallible<T> = rusqlite::Result<T>;

/// A throw in the TypeScript: the transaction is rolled back and the channel answers an error.
fn broken(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(message.into().into())
}

// ── Versions ───────────────────────────────────────────────────────

/// `PipelineVersionRow`, as far as this needs it.
pub(crate) struct Version {
    pub(crate) id: Sql,
    pub(crate) number: Sql,
}

/// `ensureCurrentVersion`: the version the pipeline is on, filing a v1 of its live graph (and
/// binding the items on it that are bound to none) where it has never had one.
pub(crate) fn ensure_current_version(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline_id: &str,
) -> Fallible<Option<Version>> {
    let current: Option<Sql> = connection
        .query_row(
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            [pipeline_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(None);
    };
    if current != Sql::Null
        && let Some(version) = version_row(connection, &current)?
    {
        return Ok(Some(version));
    }
    let version = create_pipeline_version(connection, ids, now, pipeline_id)?;
    connection.execute(
        "UPDATE items SET pipeline_version_id = ?1 WHERE pipeline_id = ?2 AND pipeline_version_id IS NULL",
        (&version.id, pipeline_id),
    )?;
    Ok(Some(version))
}

fn version_row(connection: &Connection, id: &Sql) -> Fallible<Option<Version>> {
    connection
        .query_row(
            "SELECT id, number FROM pipeline_versions WHERE id = ?1",
            [id],
            |row| {
                Ok(Version {
                    id: row.get(0)?,
                    number: row.get(1)?,
                })
            },
        )
        .optional()
}

/// `createPipelineVersion(db, pipelineId, null, null)`: the live graph frozen as the next number,
/// and the pipeline pointed at it.
pub(crate) fn create_pipeline_version(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline_id: &str,
) -> Fallible<Version> {
    let snapshot = live_snapshot(connection, pipeline_id)?;
    let highest: Option<Sql> = connection
        .query_row(
            "SELECT number FROM pipeline_versions WHERE pipeline_id = ?1 ORDER BY number DESC LIMIT 1",
            [pipeline_id],
            |row| row.get(0),
        )
        .optional()?;
    let number = match highest {
        None | Some(Sql::Null) => Sql::Integer(1),
        Some(Sql::Integer(highest)) => Sql::Integer(highest + 1),
        Some(other) => bind(&js::number(js::sql_to_number((&other).into()) + 1.0)),
    };
    let id = ids.new_id();
    connection.execute(
        "INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL)",
        rusqlite::params_from_iter([
            Sql::Text(id.clone()),
            Sql::Text(pipeline_id.to_owned()),
            number.clone(),
            Sql::Text(Value::Array(snapshot.steps.into_iter().map(Value::Object).collect()).to_string()),
            Sql::Text(Value::Array(snapshot.routes.into_iter().map(Value::Object).collect()).to_string()),
            bind(&snapshot.entry_step_id),
            Sql::Text(Value::Array(snapshot.entry_rules).to_string()),
            Sql::Integer(now),
        ]),
    )?;
    connection.execute(
        "UPDATE pipelines SET current_version_id = ?2 WHERE id = ?1",
        (pipeline_id, &id),
    )?;
    Ok(Version {
        id: Sql::Text(id),
        number,
    })
}

// ── PipelineGraphSnapshotSchema ─────────────────────────────────────

/// A graph document, as `PipelineGraphSnapshotSchema` parses one: each step and route in the
/// schema's own key order with its defaults filled in, every other key dropped.
pub(crate) struct Snapshot {
    pub(crate) steps: Vec<Map<String, Value>>,
    pub(crate) routes: Vec<Map<String, Value>>,
    pub(crate) entry_step_id: Value,
    pub(crate) entry_rules: Vec<Value>,
}

/// `versionSnapshot` / `snapshotOf`: the document a version row holds, or nothing where its JSON
/// is not one this build reads. A column that is not JSON at all fails the read, as drizzle's
/// `JSON.parse` throws.
pub(crate) fn stored_snapshot(
    connection: &Connection,
    version_id: &Sql,
) -> Fallible<Option<Snapshot>> {
    let row: Option<(Sql, Sql, Sql, Sql)> = connection
        .query_row(
            "SELECT steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
            [version_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((steps, routes, entry_step_id, entry_rules)) = row else {
        return Ok(None);
    };
    let steps = json_column(&steps)?;
    let routes = json_column(&routes)?;
    let entry_rules = json_column(&entry_rules)?;
    Ok(snapshot(
        &steps,
        &routes,
        Some(&raw(&entry_step_id)),
        Some(&entry_rules),
    ))
}

/// `liveSnapshot`: the graph as it stands, parsed (a parse that fails throws).
pub(crate) fn live_snapshot(connection: &Connection, pipeline_id: &str) -> Fallible<Snapshot> {
    let mut statement = connection.prepare(
        "SELECT id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, \
         plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, timeout_ms, \
         watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief \
         FROM pipeline_steps WHERE (pipeline_id = ?1 AND retired_version IS NULL) ORDER BY position ASC",
    )?;
    let rows: Vec<Vec<Sql>> = statement
        .query_map([pipeline_id], |row| {
            (0..23).map(|index| row.get(index)).collect()
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    let mut steps = Vec::with_capacity(rows.len());
    for row in &rows {
        steps.push(Value::Object(to_step(row)?));
    }

    let mut statement = connection.prepare(
        "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit \
         FROM step_routes WHERE pipeline_id = ?1 ORDER BY position ASC",
    )?;
    let routes: Vec<Value> = statement
        .query_map([pipeline_id], |row| {
            let mut route = Map::new();
            for (index, key) in [
                "id",
                "pipelineId",
                "fromStepId",
                "resultKey",
                "label",
                "tone",
                "target",
                "position",
                "traversalLimit",
            ]
            .iter()
            .enumerate()
            {
                let value: Sql = row.get(index)?;
                route.insert((*key).to_owned(), raw(&value));
            }
            Ok(Value::Object(route))
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);

    let pipeline: Option<(Sql, Sql)> = connection
        .query_row(
            "SELECT entry_step_id, entry_rules FROM pipelines WHERE id = ?1",
            [pipeline_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (entry_step_id, entry_rules) = match pipeline {
        Some((entry_step_id, entry_rules)) => {
            // `EntryRulesSchema.safeParse(row.entryRules).data ?? []`.
            let rules = entry_rules_of(Some(&json_column(&entry_rules)?)).unwrap_or_default();
            (raw(&entry_step_id), Value::Array(rules))
        }
        None => (Value::Null, json!([])),
    };
    snapshot(
        &Value::Array(steps),
        &Value::Array(routes),
        Some(&entry_step_id),
        Some(&entry_rules),
    )
    .ok_or_else(|| broken("the live graph fails PipelineGraphSnapshotSchema"))
}

/// `toStep`: a `pipeline_steps` row as `PipelineStep`, the columns the TypeScript parses parsed.
pub(crate) fn to_step(row: &[Sql]) -> Fallible<Map<String, Value>> {
    let column = |index: usize| row.get(index).cloned().unwrap_or(Sql::Null);
    let flag = |index: usize| Value::Bool(js::drizzle_bool((&column(index)).into()));
    let workspace_mode = match column(10) {
        Sql::Text(mode) if mode == "isolated" || mode == "read" => Value::String(mode),
        _ => Value::String("isolated".to_owned()),
    };
    let inputs = inputs_of(Some(&json_column(&column(15))?)).unwrap_or_else(|| json!({}));
    let watch = match (column(17), column(18)) {
        (Sql::Null, _) | (_, Sql::Null) => Value::Null,
        (every, give_up) => {
            let mut watch = Map::new();
            watch.insert("everyMinutes".to_owned(), raw(&every));
            watch.insert("giveUpAfterHours".to_owned(), raw(&give_up));
            if js::drizzle_bool((&column(19)).into()) {
                watch.insert("neverGivesUp".to_owned(), Value::Bool(true));
            }
            Value::Object(watch)
        }
    };
    let results = match json_column(&column(20))? {
        Value::Array(results) => results
            .iter()
            .map(step_result)
            .collect::<Option<Vec<Value>>>()
            .map_or_else(|| json!([]), Value::Array),
        _ => json!([]),
    };
    // `storedBrief`: none for an empty or unreadable list.
    let brief = match brief_of(&json_column(&column(22))?) {
        Some(Value::Array(parts)) if !parts.is_empty() => Value::Array(parts),
        _ => Value::Null,
    };
    let mut step = Map::new();
    for (key, value) in [
        ("id", raw(&column(0))),
        ("pipelineId", raw(&column(1))),
        ("position", raw(&column(2))),
        ("name", raw(&column(3))),
        ("type", raw(&column(4))),
        ("agentId", raw(&column(5))),
        ("entryAction", raw(&column(6))),
        ("instructionsSummary", raw(&column(7))),
        ("isTerminal", flag(8)),
        ("planMode", flag(9)),
        ("workspaceMode", workspace_mode),
        ("workspaceId", raw(&column(11))),
        ("offBoard", flag(12)),
        ("ownerPersonId", raw(&column(13))),
        ("ownerGroupId", raw(&column(14))),
        ("inputs", inputs),
        ("timeoutMs", raw(&column(16))),
        ("watch", watch),
        ("results", results),
        ("moduleVersion", raw(&column(21))),
        ("brief", brief),
    ] {
        step.insert(key.to_owned(), value);
    }
    Ok(step)
}

/// `PipelineGraphSnapshotSchema.safeParse({ steps, routes, entryStepId, entryRules })`.
fn snapshot(
    steps: &Value,
    routes: &Value,
    entry_step_id: Option<&Value>,
    entry_rules: Option<&Value>,
) -> Option<Snapshot> {
    let steps = steps
        .as_array()?
        .iter()
        .map(snapshot_step)
        .collect::<Option<Vec<_>>>()?;
    let routes = routes
        .as_array()?
        .iter()
        .map(snapshot_route)
        .collect::<Option<Vec<_>>>()?;
    let entry_step_id = defaulted(entry_step_id, Value::Null, nullable_string)?;
    let entry_rules = match entry_rules {
        None => Vec::new(),
        some => entry_rules_of(some)?,
    };
    Some(Snapshot {
        steps,
        routes,
        entry_step_id,
        entry_rules,
    })
}

/// `PipelineStepViewSchema.extend({ offBoard, ownerPersonId, ownerGroupId })`.
pub(crate) fn snapshot_step(value: &Value) -> Option<Map<String, Value>> {
    let step = value.as_object()?;
    let get = |key: &str| step.get(key);
    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), value);
    };
    put("id", string(get("id"))?);
    put("pipelineId", string(get("pipelineId"))?);
    put("position", number(get("position"))?);
    put("name", string(get("name"))?);
    put(
        "type",
        one_of(get("type"), &["agent", "user", "builtin", "module"])?,
    );
    put(
        "agentId",
        defaulted(get("agentId"), Value::Null, nullable_string)?,
    );
    put("entryAction", nullable_string(get("entryAction"))?);
    put(
        "instructionsSummary",
        nullable_string(get("instructionsSummary"))?,
    );
    put("isTerminal", boolean(get("isTerminal"))?);
    put("planMode", boolean(get("planMode"))?);
    put(
        "workspaceMode",
        defaulted(get("workspaceMode"), json!("isolated"), |value| {
            one_of(value, &["isolated", "read"])
        })?,
    );
    put(
        "workspaceId",
        defaulted(get("workspaceId"), Value::Null, nullable_string)?,
    );
    put("inputs", defaulted(get("inputs"), json!({}), inputs_of)?);
    put(
        "timeoutMs",
        defaulted(get("timeoutMs"), Value::Null, |value| {
            nullable(value, positive_integer)
        })?,
    );
    put(
        "watch",
        defaulted(get("watch"), Value::Null, |value| nullable(value, watch_of))?,
    );
    put(
        "results",
        defaulted(get("results"), json!([]), |value| {
            value?
                .as_array()?
                .iter()
                .map(step_result)
                .collect::<Option<Vec<_>>>()
                .map(Value::Array)
        })?,
    );
    put(
        "moduleVersion",
        defaulted(get("moduleVersion"), Value::Null, |value| {
            nullable(value, positive_integer)
        })?,
    );
    put(
        "brief",
        defaulted(get("brief"), Value::Null, |value| match value {
            Some(Value::Null) => Some(Value::Null),
            Some(other) => brief_of(other),
            None => None,
        })?,
    );
    put(
        "offBoard",
        defaulted(get("offBoard"), json!(false), boolean)?,
    );
    put(
        "ownerPersonId",
        defaulted(get("ownerPersonId"), Value::Null, nullable_string)?,
    );
    put(
        "ownerGroupId",
        defaulted(get("ownerGroupId"), Value::Null, nullable_string)?,
    );
    Some(out)
}

/// `StepRouteViewSchema`.
pub(crate) fn snapshot_route(value: &Value) -> Option<Map<String, Value>> {
    let route = value.as_object()?;
    let get = |key: &str| route.get(key);
    let mut out = Map::new();
    for key in ["id", "pipelineId", "fromStepId", "resultKey", "label"] {
        out.insert(key.to_owned(), string(get(key))?);
    }
    out.insert(
        "tone".to_owned(),
        one_of(get("tone"), &["success", "warning", "info", "danger"])?,
    );
    out.insert("target".to_owned(), string(get("target"))?);
    out.insert("position".to_owned(), number(get("position"))?);
    out.insert(
        "traversalLimit".to_owned(),
        defaulted(get("traversalLimit"), Value::Null, |value| {
            nullable(value, |value| {
                let limit = integer(value)?;
                (limit.as_f64()? >= 1.0).then_some(limit)
            })
        })?,
    );
    Some(out)
}

/// `StepResultSchema`.
fn step_result(value: &Value) -> Option<Value> {
    let result = value.as_object()?;
    let mut out = Map::new();
    out.insert("key".to_owned(), filled_string(result.get("key"))?);
    out.insert("label".to_owned(), filled_string(result.get("label"))?);
    out.insert(
        "tone".to_owned(),
        defaulted(result.get("tone"), json!("info"), |value| {
            one_of(value, &["success", "warning", "info", "danger"])
        })?,
    );
    out.insert(
        "requiresComment".to_owned(),
        defaulted(result.get("requiresComment"), json!(false), boolean)?,
    );
    Some(Value::Object(out))
}

/// `StepWatchSchema`.
fn watch_of(value: Option<&Value>) -> Option<Value> {
    let watch = value?.as_object()?;
    let mut out = Map::new();
    out.insert(
        "everyMinutes".to_owned(),
        number(watch.get("everyMinutes"))?,
    );
    out.insert(
        "giveUpAfterHours".to_owned(),
        defaulted(
            watch.get("giveUpAfterHours"),
            json!(DEFAULT_WATCH_GIVE_UP_HOURS),
            number,
        )?,
    );
    if let Some(never) = watch.get("neverGivesUp") {
        out.insert("neverGivesUp".to_owned(), boolean(Some(never))?);
    }
    Some(Value::Object(out))
}

/// `StepBriefSchema`: a list of parts, each one of three shapes by `show`.
fn brief_of(value: &Value) -> Option<Value> {
    value
        .as_array()?
        .iter()
        .map(|part| {
            let part = part.as_object()?;
            let mut out = Map::new();
            let show = part.get("show")?.as_str()?;
            out.insert("show".to_owned(), json!(show));
            match show {
                "output" => {
                    out.insert("step".to_owned(), filled_string(part.get("step"))?);
                }
                "comment" => {
                    for key in ["kind", "role"] {
                        if let Some(value) = part.get(key) {
                            out.insert(key.to_owned(), filled_string(Some(value))?);
                        }
                    }
                }
                "field" => {
                    out.insert("field".to_owned(), filled_string(part.get("field"))?);
                }
                _ => return None,
            }
            Some(Value::Object(out))
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

/// `EntryRulesSchema`.
pub(crate) fn entry_rules_of(value: Option<&Value>) -> Option<Vec<Value>> {
    value?
        .as_array()?
        .iter()
        .map(|rule| {
            let rule = rule.as_object()?;
            let mut out = Map::new();
            out.insert("kind".to_owned(), filled_string(rule.get("kind"))?);
            for key in ["field", "module"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), filled_string(Some(value))?);
                }
            }
            for key in ["moduleVersion", "timeoutMs"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), positive_integer(Some(value))?);
                }
            }
            if let Some(types) = rule.get("types") {
                let types = types.as_array()?;
                if types.is_empty() {
                    return None;
                }
                let types = types
                    .iter()
                    .map(|kind| filled_string(Some(kind)))
                    .collect::<Option<Vec<_>>>()?;
                out.insert("types".to_owned(), Value::Array(types));
            }
            if let Some(message) = rule.get("message") {
                out.insert("message".to_owned(), filled_string(Some(message))?);
            }
            Some(Value::Object(out))
        })
        .collect()
}

/// `StepInputsSchema`: a record of strings, numbers and booleans.
fn inputs_of(value: Option<&Value>) -> Option<Value> {
    let inputs = value?.as_object()?;
    inputs
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(_) | Value::Bool(_) => value.clone(),
                Value::Number(_) => number(Some(value))?,
                _ => return None,
            };
            Some((key.clone(), value))
        })
        .collect::<Option<Map<String, Value>>>()
        .map(Value::Object)
}

// ── zod's primitives ───────────────────────────────────────────────

/// `.default(fallback)`: the fallback for an absent key, `check` for anything else.
fn defaulted(
    value: Option<&Value>,
    fallback: Value,
    check: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Option<Value> {
    match value {
        None => Some(fallback),
        some => check(some),
    }
}

/// `.nullable()`.
fn nullable(
    value: Option<&Value>,
    check: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Option<Value> {
    match value {
        Some(Value::Null) => Some(Value::Null),
        other => check(other),
    }
}

fn string(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| value.is_string()).cloned()
}

/// `z.string().min(1)`.
fn filled_string(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
        .cloned()
}

fn nullable_string(value: Option<&Value>) -> Option<Value> {
    nullable(value, string)
}

fn boolean(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| value.is_boolean()).cloned()
}

/// `z.enum(options)`.
fn one_of(value: Option<&Value>, options: &[&str]) -> Option<Value> {
    value
        .filter(|value| value.as_str().is_some_and(|text| options.contains(&text)))
        .cloned()
}

/// `z.number()`, written as JavaScript holds it.
fn number(value: Option<&Value>) -> Option<Value> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    Some(js::number(number))
}

/// `z.number().int()`: a safe integer.
fn integer(value: Option<&Value>) -> Option<Value> {
    let number = number(value)?;
    let it = number.as_f64()?;
    (it.fract() == 0.0 && it.abs() <= MAX_SAFE).then_some(number)
}

/// `z.number().int().positive()`.
fn positive_integer(value: Option<&Value>) -> Option<Value> {
    let number = integer(value)?;
    (number.as_f64()? > 0.0).then_some(number)
}

// ── Columns and values ─────────────────────────────────────────────

/// A column as better-sqlite3 hands it to JavaScript.
pub(super) fn raw(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => json!(integer),
        Sql::Real(real) => js::number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        Sql::Blob(bytes) => json!({ "type": "Buffer", "data": bytes }),
    }
}

/// A value as drizzle binds it: a boolean as 0 or 1, anything else as itself.
fn bind(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => number.as_i64().map_or_else(
            || Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
            Sql::Integer,
        ),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// A JSON column as drizzle reads it: NULL stays null, anything else is `JSON.parse`d, keys in
/// the order JavaScript gives an object's own keys.
pub(super) fn json_column(value: &Sql) -> Fallible<Value> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js::number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text)
        .map(js_key_order)
        .map_err(|error| broken(format!("JSON.parse: {error}")))
}

/// An object's keys as JavaScript orders them: integer-like keys first, ascending, then the rest
/// in the order they were written.
pub(super) fn js_key_order(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(js_key_order).collect()),
        Value::Object(fields) => {
            let mut indices: Vec<(u32, String, Value)> = Vec::new();
            let mut rest = Map::new();
            for (key, value) in fields {
                match array_index(&key) {
                    Some(index) => indices.push((index, key, js_key_order(value))),
                    None => {
                        rest.insert(key, js_key_order(value));
                    }
                }
            }
            indices.sort_by_key(|(index, _, _)| *index);
            let mut out: Map<String, Value> = indices
                .into_iter()
                .map(|(_, key, value)| (key, value))
                .collect();
            out.extend(rest);
            Value::Object(out)
        }
        other => other,
    }
}

/// A key JavaScript treats as an array index: `0`, or digits without a leading zero, below 2³²−1.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || !key.bytes().all(|byte| byte.is_ascii_digit())
        || (key.len() > 1 && key.starts_with('0'))
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

/// `versionForArrival(db, pipelineId, stepId)`: the current version, unless the step is retired,
/// when it is the last version that still holds it (the one `retired_version` names, verified,
/// else the newest that has it), else the current one. `None` for a pipeline that does not exist.
pub(crate) fn version_for_arrival(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline_id: &str,
    step_id: &str,
) -> Fallible<Option<Version>> {
    let Some(current) = ensure_current_version(connection, ids, now, pipeline_id)? else {
        return Ok(None);
    };
    let retired: Option<Sql> = connection
        .query_row(
            "SELECT retired_version FROM pipeline_steps WHERE pipeline_id = ?1 AND id = ?2 AND retired_version IS NOT NULL",
            [pipeline_id, step_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(retired) = retired else {
        return Ok(Some(current));
    };
    let mut statement = connection.prepare(
        "SELECT id, number FROM pipeline_versions WHERE pipeline_id = ?1 ORDER BY number ASC",
    )?;
    let versions: Vec<Version> = statement
        .query_map([pipeline_id], |row| {
            Ok(Version {
                id: row.get(0)?,
                number: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    let holds_it = |version: &Version| -> Fallible<bool> {
        Ok(
            stored_snapshot(connection, &version.id)?.is_some_and(|snapshot| {
                snapshot
                    .steps
                    .iter()
                    .any(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
            }),
        )
    };
    let named = |number: &Sql| -> f64 { js::sql_to_number(number.into()) };
    if let Some(recorded) = versions
        .iter()
        .find(|version| named(&version.number) == named(&retired))
        && holds_it(recorded)?
    {
        return Ok(Some(Version {
            id: recorded.id.clone(),
            number: recorded.number.clone(),
        }));
    }
    for version in versions.iter().rev() {
        if holds_it(version)? {
            return Ok(Some(Version {
                id: version.id.clone(),
                number: version.number.clone(),
            }));
        }
    }
    Ok(Some(current))
}
