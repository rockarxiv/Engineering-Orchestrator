//! An action's output schema, answered by the core (rust/W8.md R4): what a run is asked to
//! produce (`registry.outputSchemaFor`, `outputSchemaFor` in `packages/core/src/schemas/index.ts`)
//! and whether what it produced is that (`registry.validateActionResult`, `validateActionResult`
//! with `coreLoop.ts`' refine-graph check), on the registry `registryForItem` reads.
//!
//! Which schema an item's action is held to is the core's question, answered as
//! `resultSchemaFor` answers it: the dispatched role's own definition first (an answer document
//! ajv compiles), then the name the item's type (or a role's default) gives the action, composed
//! from the project's types for `intake` and `refine`, and otherwise a role's schema by action.
//! The roles' schemas are the packs': each declares them as data ([`PackSchema`],
//! `Pack::output_schemas`), the document a provider is handed and, where the core can read it, the
//! zod schema itself ([`zod::Node`]). A result is read with zod's issues and words ([`zod`]) or
//! ajv's ([`ajv`]), and refused in the TypeScript's words, which go into the item's thread
//! (invariant 5: the engine checks the agent's claim).
//!
//! **Where the core cannot vouch, Node answers**, with the same call: an item that is not there,
//! a role's definition outside the grammar the core can tell ajv compiles, the installation's
//! (`knowledge::defined_actions`) or one a trial proposes (laid over them,
//! `registry_answers::item_definitions`), a composed document with a keyword not read here, a
//! pack's schema with a part zod reads that is not read here (a refinement, a transform, a regex;
//! a scenario chat's is read by `roles::scenario_output`, LF-1), and a decomposition's result, whose children's graph is checked by
//! `validateRefineGraph`, which the core has not ported. The assistant's is read through
//! `core-schemas-assist-rs`' port of `AssistOutputSchema.safeParse` (W8 C8a).

pub mod ajv;
mod compose;
pub mod zod;

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::ported::{items, knowledge, registry};

/// The action whose answer classifies an item (`INTAKE_ACTION`).
const INTAKE_ACTION: &str = "intake";
/// The action whose answer decomposes an item (`REFINE_ACTION`).
const REFINE_ACTION: &str = "refine";
/// The assistant's action (`ASSIST_ACTION`), whose schema the core reads through its own port.
const ASSIST_ACTION: &str = "assist";
/// A module's scenario chat's action (`SCENARIO_ACTION`), whose results `roles::scenario_output`
/// reads.
const SCENARIO_ACTION: &str = "scenario";
const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// One thing wrong with a result (`SchemaIssue`): where, from the root down, and what.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub path: Vec<Value>,
    pub message: String,
}

/// One output schema a pack's role declares (`RoleEntry.schemasByAction`), as data: what
/// `toJsonSchema()` and `mayBeAbsent` say of it, and the schema itself where the core can read it.
#[derive(Debug, Clone)]
pub struct PackSchema {
    pub action: String,
    pub document: Value,
    pub may_be_absent: bool,
    /// `None`: the schema has a part the core does not read, and Node reads its results.
    pub zod: Option<zod::Node>,
}

/// The schemas a pack writes as `{ schemas: { <action>: { document, mayBeAbsent, zod } } }`.
pub fn pack_schemas(text: &str) -> Result<Vec<PackSchema>, String> {
    let file: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let schemas = file["schemas"]
        .as_object()
        .ok_or("a schemas file with no schemas")?;
    schemas
        .iter()
        .map(|(action, schema)| {
            Ok(PackSchema {
                action: action.clone(),
                document: schema
                    .get("document")
                    .cloned()
                    .ok_or_else(|| format!("{action} has no document"))?,
                may_be_absent: schema["mayBeAbsent"] == Value::Bool(true),
                zod: match &schema["zod"] {
                    Value::Null => None,
                    node => Some(
                        zod::Node::from_value(node)
                            .map_err(|error| format!("{action}: {error}"))?,
                    ),
                },
            })
        })
        .collect()
}

/// The intake document the registry itself holds a role to: composed over the item types the
/// installed packs *ship* rather than any project's rows, as `DEVELOPER_ROLES`' system role
/// declares it (`intakeOutputSchemaFor(Object.values(DEVELOPER_ITEM_TYPES))`) and
/// `pipelines:export`'s `schemasByActionFor` writes it down. `None` for any other action.
pub(crate) fn shipped_composed_document(action: &str) -> Option<Result<Value, String>> {
    (action == INTAKE_ACTION)
        .then(|| compose::shipped_intake_document(&crate::pack::registry().item_types))
}

/// `registry.outputSchemaFor` or `registry.validateActionResult` answered on `connection`, or
/// `Ok(None)` where the answer is Node's.
pub fn answer(
    connection: &rusqlite::Connection,
    method: &str,
    args: &Value,
) -> Result<Option<Value>, String> {
    let Some(resolved) = resolve(connection, args)? else {
        return Ok(None);
    };
    match method {
        "outputSchemaFor" => Ok(output_schema_for(&resolved)),
        "validateActionResult" => match args.get("raw") {
            Some(raw) => validate_action_result(&resolved, &action_of(args), raw),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

/// `outputSchemaFor(registryForProject(db, project), action, undefined, role) ?? null`: what a
/// provider is handed for a role's action asked with no item type (`roleActions:inspect`, W8
/// LA-2), or `None` where the core cannot vouch for the schema and Node answers.
pub fn output_schema_for_role(
    connection: &rusqlite::Connection,
    project: Option<&str>,
    action: &str,
    role: &str,
) -> Result<Option<Value>, String> {
    Ok(resolve_in(
        connection,
        Subject::NoType,
        None,
        project,
        action.to_owned(),
        Some(role),
    )?
    .and_then(|resolved| output_schema_for(&resolved)))
}

/// `String(action)`.
fn action_of(args: &Value) -> String {
    match args.get("action") {
        None => "undefined".into(),
        Some(Value::String(text)) => text.clone(),
        Some(value @ Value::Number(_)) => js_number(value),
        Some(other) => other.to_string(),
    }
}

/// Which schema an item's action is held to (`resultSchemaFor`), and the name it goes by
/// (`actionSchemaName`).
enum Schema {
    /// No role declares one: the result passes through.
    None,
    /// A document ajv compiles: a role's own definition's, or a composed one.
    Document(Value),
    /// A pack's role's.
    Pack(&'static PackSchema),
}

struct Resolved {
    schema: Schema,
    named: String,
}

/// `resultSchemaFor(registryForItem(db, item), action, typeOf(item), role)`, or `None` where the
/// core cannot vouch for it.
fn resolve(connection: &rusqlite::Connection, args: &Value) -> Result<Option<Resolved>, String> {
    let Some(item_id) = args["itemId"].as_str() else {
        return Ok(None);
    };
    let row = connection
        .query_row(
            "SELECT type_id, project_id, pipeline_id, trial_at FROM items WHERE id = ?1",
            [item_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Sql>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((type_id, project, pipeline, trial_at)) = row else {
        return Ok(None);
    };
    // `registryForItem`: a trial's proposed actions laid over the installation's (rust/W8.md LE-2).
    let trial = pipeline.filter(|_| !matches!(trial_at, Sql::Null));
    let action = action_of(args);
    resolve_in(
        connection,
        Subject::Item(type_id.as_deref()),
        trial.as_deref(),
        project.as_deref(),
        action,
        args["role"].as_str(),
    )
}

/// What an action's schema is asked for: an item's type (`typeOf(item)`, an unknown type read as
/// `UNKNOWN_ITEM_TYPE`), or no type at all (`roleActions:inspect`).
#[derive(Clone, Copy)]
enum Subject<'a> {
    Item(Option<&'a str>),
    NoType,
}

/// `resultSchemaFor(registryForProject(db, project), action, type, role)`, or `None` where the
/// core cannot vouch for it.
fn resolve_in(
    connection: &rusqlite::Connection,
    subject: Subject<'_>,
    trial: Option<&str>,
    project: Option<&str>,
    action: String,
    role: Option<&str>,
) -> Result<Option<Resolved>, String> {
    // `(role as string | null) ?? null`: anything but a name finds no definition.
    if let Some(role) = role {
        let Some(defined) =
            crate::core::supervisor::registry_answers::item_definitions(connection, trial)?
        else {
            return Ok(None);
        };
        let definition = defined
            .iter()
            .filter(|(held, _)| held == role)
            .flat_map(|(_, actions)| actions)
            .find(|view| view["action"].as_str() == Some(action.as_str()));
        if let Some(definition) = definition {
            let document =
                core_schemas_actiondefinition_rs::port::action_answer_document(definition.clone())?;
            return Ok(Some(Resolved {
                schema: Schema::Document(document),
                named: action,
            }));
        }
    }
    let named = match subject {
        Subject::Item(type_id) => schema_name(connection, type_id, &action)?,
        // `actionOverrideFor(registry, action, undefined)`: no type has an opinion.
        Subject::NoType => action.clone(),
    };
    let declared = registry::roles()
        .iter()
        .any(|role| role.schemas.contains(&named.as_str()));
    let schema = if !declared {
        Schema::None
    } else if named == INTAKE_ACTION || named == REFINE_ACTION {
        let types = knowledge::item_types_for(connection, project)?;
        let document = if named == INTAKE_ACTION {
            compose::intake_document(&types)?
        } else {
            compose::refine_document(&types)?
        };
        // A composed document ajv would refuse to compile throws in the TypeScript.
        if !ajv::vouches(&document) {
            return Ok(None);
        }
        Schema::Document(document)
    } else {
        match crate::pack::installed()
            .iter()
            .flat_map(|pack| pack.output_schemas())
            .find(|schema| schema.action == named)
        {
            Some(schema) => Schema::Pack(schema),
            // A role declares it, and no pack says what it is in Rust.
            None => return Ok(None),
        }
    };
    Ok(Some(Resolved { schema, named }))
}

/// `actionOverrideFor(registry, action, typeOf(item))?.schema ?? action`: the type's own
/// override, else the first role's default for its kind of type.
fn schema_name(
    connection: &rusqlite::Connection,
    type_id: Option<&str>,
    action: &str,
) -> Result<String, String> {
    // `getItemType(db, item.typeId) ?? UNKNOWN_ITEM_TYPE`.
    let row = match type_id {
        None => None,
        Some(id) => connection
            .query_row(
                "SELECT container, action_overrides FROM item_types WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?,
    };
    let (container, overrides) = match row {
        None => (false, Value::Object(Map::new())),
        Some((container, overrides)) => (
            items::js_bool(&container),
            knowledge::action_overrides_of(&items::json_column(
                &overrides,
                "item_types.action_overrides",
            )?),
        ),
    };
    if let Some(schema) = overrides
        .get(action)
        .and_then(|override_| override_["schema"].as_str())
    {
        return Ok(schema.to_owned());
    }
    let defaults = registry::roles()
        .iter()
        .flat_map(|role| role.action_defaults)
        .find(|defaults| defaults.action == action);
    Ok(match defaults {
        Some(defaults) if container => defaults.container.schema.to_owned(),
        Some(defaults) => defaults.leaf.schema.to_owned(),
        None => action.to_owned(),
    })
}

fn output_schema_for(resolved: &Resolved) -> Option<Value> {
    Some(match &resolved.schema {
        Schema::None => Value::Null,
        Schema::Document(document) => provider_schema(document.clone(), false),
        Schema::Pack(schema) => provider_schema(schema.document.clone(), schema.may_be_absent),
    })
}

/// `validateResultAgainst(zodOutputSchema(ScenarioOutputSchema), "scenario", raw)`: what
/// `registry.validateActionResult` answers for a module scenario chat's result, by the same path
/// (`apps/shell/tests/ported/scenario_output.rs` holds it to the TypeScript's).
pub fn validate_scenario_result(raw: &Value) -> Result<Option<Value>, String> {
    // Only its name and that the core reads no zod of it matter on this path.
    static SCENARIO: std::sync::LazyLock<PackSchema> = std::sync::LazyLock::new(|| PackSchema {
        action: SCENARIO_ACTION.to_owned(),
        document: Value::Null,
        may_be_absent: false,
        zod: None,
    });
    let resolved = Resolved {
        schema: Schema::Pack(&SCENARIO),
        named: SCENARIO_ACTION.to_owned(),
    };
    validate_action_result(&resolved, SCENARIO_ACTION, raw)
}

/// `validateActionResult` and, for a decomposition, its graph: `{ ok: true, value }` or
/// `{ ok: false, error }`, or `None` where Node reads the result.
fn validate_action_result(
    resolved: &Resolved,
    action: &str,
    raw: &Value,
) -> Result<Option<Value>, String> {
    let outcome = |raw: &Value| core_schemas_clarification_rs::port::unwrap_outcome(raw.clone());
    let fenced = || -> Result<Value, String> {
        outcome(&core_schemas_clarification_rs::port::parse_if_fenced(
            raw.clone(),
        )?)
    };
    let parsed = match &resolved.schema {
        Schema::None => {
            return Ok(Some(
                json!({ "ok": true, "value": strip_bleed(js_ordered(outcome(raw)?)) }),
            ));
        }
        Schema::Document(document) => {
            if !ajv::vouches(document) {
                return Ok(None);
            }
            let raw = js_ordered(fenced()?);
            // What `parse` throws is thrown on: the run's check fails as it does in Node. A
            // pattern's test not settled here is the backend's to answer.
            let Some(issues) = ajv::parse(document, &raw)? else {
                return Ok(None);
            };
            if issues.is_empty() {
                Ok(raw)
            } else {
                Err(issues)
            }
        }
        // The assistant's: a preprocess and refinements, as `core-schemas-assist-rs` ports
        // `AssistOutputSchema.safeParse` (W8 C8a).
        Schema::Pack(schema) if schema.zod.is_none() && resolved.named == ASSIST_ACTION => {
            let parsed = core_schemas_assist_rs::port::assist_output_safe_parse(fenced()?)?;
            if parsed["success"] == Value::Bool(true) {
                Ok(parsed["data"].clone())
            } else {
                Err(parsed["issues"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|issue| Issue {
                        path: issue["path"].as_array().cloned().unwrap_or_default(),
                        message: issue["message"].as_str().unwrap_or_default().to_owned(),
                    })
                    .collect())
            }
        }
        // A module's scenario chat's: its refinements and regexes, read as
        // `roles::scenario_output` reads them (rust/W8.md LD-1), a result it refuses in zod's
        // issues and words (LF-1).
        Schema::Pack(schema) if schema.zod.is_none() && resolved.named == SCENARIO_ACTION => {
            crate::core::roles::scenario_output::parse(&fenced()?).map_err(|issues| {
                issues
                    .into_iter()
                    .map(|issue| Issue {
                        path: issue.path.into_iter().map(Value::String).collect(),
                        message: issue.message,
                    })
                    .collect()
            })
        }
        Schema::Pack(schema) => {
            let Some(node) = &schema.zod else {
                return Ok(None);
            };
            match zod::parse(node, &fenced()?) {
                Ok(parsed) => parsed,
                Err(zod::Unread) => return Ok(None),
            }
        }
    };
    Ok(Some(match parsed {
        // A decomposition's children, past what a schema can say (`validateRefineGraph`, W8
        // LA-2): every index names a sibling, none itself, and the whole is acyclic.
        Ok(value) if resolved.named == REFINE_ACTION => {
            let value = strip_bleed(value);
            let children = core_schemas_refine_rs::port::refine_children(value.clone())?;
            let graph = refinegraph_rs::port::validate_refine_graph(Value::Array(children))?;
            if graph["ok"] == Value::Bool(true) {
                json!({ "ok": true, "value": value })
            } else {
                json!({
                    "ok": false,
                    "error": format!(
                        "The children parsed, but their dependency graph is invalid:\n{}",
                        graph["error"].as_str().unwrap_or_default()
                    ),
                })
            }
        }
        Ok(value) => json!({ "ok": true, "value": strip_bleed(value) }),
        Err(issues) => {
            let issues = Value::Array(
                issues
                    .into_iter()
                    .map(|issue| json!({ "path": issue.path, "message": issue.message }))
                    .collect(),
            );
            json!({
                "ok": false,
                "error": format!(
                    "The result did not match the required schema for \"{action}\":\n{}",
                    core_schemas_outputschema_rs::port::format_issues(issues)?
                ),
            })
        }
    }))
}

// ── providerSchemaFor ─────────────────────────────────────────────────────────────────────────

const EMBEDDED_BRANCH_PREFIX: &str = "outcome_";
const EMBEDDED_BRANCH_ID: &str = "urn:eo:output-schema:";
const REFERENCE_KEYWORDS: [&str; 9] = [
    "$ref",
    "$id",
    "$anchor",
    "$defs",
    "$dynamicRef",
    "$dynamicAnchor",
    "$recursiveRef",
    "$recursiveAnchor",
    "definitions",
];

/// `CLARIFICATION_REQUIRED.toJsonSchema()`, zod's document for `ClarificationRequiredSchema`
/// (`io: "input"`), as `core-schemas-index-rs` holds it.
fn clarification_document() -> Value {
    let text = json!({ "type": "string", "minLength": 1 });
    let options = json!({ "default": [], "type": "array", "items": { "type": "string" } });
    let question = json!({
        "type": "object",
        "properties": {
            "id": text, "question": text, "why": text, "options": options,
            "allow_free_text": { "default": true, "type": "boolean" },
        },
        "required": ["id", "question", "why"],
    });
    json!({
        "$schema": JSON_SCHEMA_DIALECT,
        "type": "object",
        "properties": {
            "status": { "type": "string", "const": "clarification_required" },
            "questions": { "minItems": 1, "type": "array", "items": question },
        },
        "required": ["status", "questions"],
    })
}

/// `carriesReferences`.
fn carries_references(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(carries_references),
        Value::Object(fields) => fields.iter().any(|(key, child)| {
            REFERENCE_KEYWORDS.contains(&key.as_str()) || carries_references(child)
        }),
        _ => false,
    }
}

/// `placeBranch`: inline, or embedded under `$defs` where it refers to itself.
fn place_branch(document: Value, index: usize, defs: &mut Map<String, Value>) -> Value {
    let mut copy = match document {
        Value::Bool(true) => return json!({}),
        Value::Bool(false) => return json!({ "not": {} }),
        Value::Object(fields) => fields,
        other => return other,
    };
    copy.shift_remove("$schema");
    if !carries_references(&Value::Object(copy.clone())) {
        return Value::Object(copy);
    }
    if !copy.get("$id").is_some_and(Value::is_string) {
        copy.insert("$id".into(), json!(format!("{EMBEDDED_BRANCH_ID}{index}")));
    }
    defs.insert(
        format!("{EMBEDDED_BRANCH_PREFIX}{index}"),
        Value::Object(copy),
    );
    json!({ "$ref": format!("#/$defs/{EMBEDDED_BRANCH_PREFIX}{index}") })
}

/// `providerSchemaFor(schema)`: the action's own answer or a request to be told something first,
/// under `outcome`, in the dialect of the document it carries.
fn provider_schema(document: Value, may_be_absent: bool) -> Value {
    let dialect = core_schemas_outputschema_rs::port::dialect_of(document.clone())
        .unwrap_or_else(|_| json!(JSON_SCHEMA_DIALECT));
    let mut defs = Map::new();
    let branches: Vec<Value> = [clarification_document(), document]
        .into_iter()
        .enumerate()
        .map(|(index, branch)| place_branch(branch, index, &mut defs))
        .collect();
    let mut wrapper = Map::new();
    wrapper.insert("$schema".into(), dialect);
    wrapper.insert("type".into(), json!("object"));
    wrapper.insert(
        "properties".into(),
        json!({ "outcome": { "anyOf": branches } }),
    );
    if !may_be_absent {
        wrapper.insert("required".into(), json!(["outcome"]));
    }
    if !defs.is_empty() {
        wrapper.insert("$defs".into(), Value::Object(defs));
    }
    Value::Object(wrapper)
}

// ── stripBleed ────────────────────────────────────────────────────────────────────────────────

/// `stripFieldTagBleed(key, value)`: a closing tag named after the field's own key, and a
/// `</invoke>` after it, at the very end (`\s*</KEY>\s*(?:</invoke>\s*)?$`, `\s` JavaScript's
/// whitespace); as `core-schemas-index-rs` ports it.
fn strip_field_tag_bleed(key: &str, value: &str) -> String {
    let tag = format!("</{key}>");
    let skip_ws = |s: &str| s.trim_start_matches(eo_js::is_js_whitespace).len();
    let matches_from = |rest: &str| {
        let rest = &rest[rest.len() - skip_ws(rest)..];
        let Some(rest) = rest.strip_prefix(tag.as_str()) else {
            return false;
        };
        let rest = rest.trim_start_matches(eo_js::is_js_whitespace);
        rest.is_empty()
            || rest
                .strip_prefix("</invoke>")
                .is_some_and(|rest| skip_ws(rest) == 0)
    };
    let mut after_ws = false;
    for (at, c) in value.char_indices() {
        if !after_ws && matches_from(&value[at..]) {
            return value[..at].to_owned();
        }
        after_ws = eo_js::is_js_whitespace(c);
    }
    value.to_owned()
}

/// `stripBleed`: a result's own top-level string fields, each stripped of its key's tag.
fn strip_bleed(value: Value) -> Value {
    let Value::Object(fields) = value else {
        return value;
    };
    let mut out = Map::new();
    for key in js_keys(&fields) {
        let field = match &fields[key] {
            Value::String(text) => Value::String(strip_field_tag_bleed(key, text)),
            other => other.clone(),
        };
        js_object_insert(&mut out, key.to_owned(), field);
    }
    Value::Object(out)
}

// ── JavaScript's values ───────────────────────────────────────────────────────────────────────

/// An array index as a property key (`CanonicalNumericIndexString` below 2³² − 1).
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// An object's keys in JavaScript's order: array indices first, ascending, then the rest as
/// they were inserted.
pub(crate) fn js_keys(object: &Map<String, Value>) -> Vec<&str> {
    let mut indices: Vec<(u32, &str)> = object
        .keys()
        .filter_map(|key| array_index(key).map(|n| (n, key.as_str())))
        .collect();
    indices.sort_unstable_by_key(|(n, _)| *n);
    indices
        .into_iter()
        .map(|(_, key)| key)
        .chain(
            object
                .keys()
                .map(String::as_str)
                .filter(|key| array_index(key).is_none()),
        )
        .collect()
}

/// `object[key] = value`: in place where the key is there, else where JavaScript puts it.
pub(crate) fn js_object_insert(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|held| array_index(held).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// The value as `JSON.parse` of its text would hold it: every object's keys in JavaScript's order.
fn js_ordered(value: Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.into_iter().map(js_ordered).collect()),
        Value::Object(mut fields) => {
            let keys: Vec<String> = js_keys(&fields).into_iter().map(str::to_owned).collect();
            let mut out = Map::new();
            for key in keys {
                if let Some(field) = fields.shift_remove(&key) {
                    out.insert(key, js_ordered(field));
                }
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// `String(n)` for a JSON number.
pub(crate) fn js_number(value: &Value) -> String {
    eo_js::number_to_string(value.as_f64().unwrap_or(f64::NAN))
}

/// Equal as `===` holds two primitives and `fast-deep-equal` two values: numbers by value.
pub(crate) fn js_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| js_equal(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, x)| y.get(key).is_some_and(|y| js_equal(x, y)))
        }
        _ => a == b,
    }
}

/// `util.parsedType`, for a JSON value or `undefined`.
pub(crate) fn parsed_type(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_in_javascripts_order() {
        let mut object = Map::new();
        js_object_insert(&mut object, "b".into(), json!(1));
        js_object_insert(&mut object, "2".into(), json!(2));
        js_object_insert(&mut object, "1".into(), json!(3));
        js_object_insert(&mut object, "b".into(), json!(4));
        assert_eq!(Value::Object(object).to_string(), r#"{"1":3,"2":2,"b":4}"#);
        assert_eq!(
            js_ordered(json!({ "x": { "b": 1, "0": 2 } })).to_string(),
            r#"{"x":{"0":2,"b":1}}"#
        );
    }

    #[test]
    fn a_fields_own_tag_is_stripped_from_its_end() {
        assert_eq!(
            strip_bleed(json!({ "note": "Filed it. \n</note> </invoke>\n", "n": 1 })),
            json!({ "note": "Filed it.", "n": 1 })
        );
        assert_eq!(strip_field_tag_bleed("note", "a</note> x"), "a</note> x");
    }

    #[test]
    fn the_provider_is_handed_the_answer_beside_a_clarification() {
        let wrapped = provider_schema(json!({ "type": "object" }), false);
        assert_eq!(wrapped["required"], json!(["outcome"]));
        assert_eq!(
            wrapped["properties"]["outcome"]["anyOf"][1],
            json!({ "type": "object" })
        );
        let embedded = provider_schema(json!({ "$defs": {} }), true);
        assert!(embedded.get("required").is_none());
        assert_eq!(
            embedded["$defs"]["outcome_1"]["$id"],
            json!("urn:eo:output-schema:1")
        );
    }
}
