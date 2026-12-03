//! `parseExport` and `PipelineExportSchema` as the template history reads them: a shipped
//! version's pack, in the key order zod's parse writes it (each schema's own order, its defaults
//! filled in, keys it does not know dropped, the loose ones' kept after), refused where
//! `parseExport` refuses it.
//!
//! The order matters because the parse is what EO stores: `template_versions.document` is
//! `JSON.stringify` of it, and its digest is the sha256 of that text. So this is checked against
//! what the TypeScript parse makes of every shipped history file
//! (`apps/shell/tests/ported/templates.rs`). What it does not do is the schema's every check: a
//! history file is EO's own, checked file by file by `history.test.ts`, and the checks kept here
//! are the shape this reads and `parseExport`'s refusals.

use serde_json::{Map, Value};

/// `PIPELINE_EXPORT_VERSION`.
pub const PIPELINE_EXPORT_VERSION: i64 = 17;

/// How a field of one schema is read.
enum Field {
    /// Required: the value shaped by the function.
    Required(fn(&Value) -> Option<Value>),
    /// `.default(…)`: the value shaped, or the default where it is missing.
    Default(fn() -> Value, fn(&Value) -> Option<Value>),
    /// `.optional()`: the value shaped, or no key where it is missing.
    Optional(fn(&Value) -> Option<Value>),
}

/// A `z.object` (or, `loose`, a `z.looseObject`) of `fields`, in their order.
fn object(raw: &Value, fields: &[(&str, Field)], loose: bool) -> Option<Value> {
    let given = raw.as_object()?;
    let mut out = Map::new();
    for (key, field) in fields {
        match (field, given.get(*key)) {
            (Field::Required(shape), Some(value))
            | (Field::Default(_, shape), Some(value))
            | (Field::Optional(shape), Some(value)) => {
                out.insert((*key).to_owned(), shape(value)?);
            }
            (Field::Default(default, _), None) => {
                out.insert((*key).to_owned(), default());
            }
            (Field::Optional(_), None) => {}
            (Field::Required(_), None) => return None,
        }
    }
    if loose {
        for (key, value) in given {
            if !fields.iter().any(|(known, _)| known == key) {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    Some(Value::Object(out))
}

fn string(value: &Value) -> Option<Value> {
    value.is_string().then(|| value.clone())
}

fn filled(value: &Value) -> Option<Value> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(|_| value.clone())
}

fn nullable_string(value: &Value) -> Option<Value> {
    (value.is_null() || value.is_string()).then(|| value.clone())
}

fn boolean(value: &Value) -> Option<Value> {
    value.is_boolean().then(|| value.clone())
}

fn number(value: &Value) -> Option<Value> {
    value.is_number().then(|| value.clone())
}

fn nullable_number(value: &Value) -> Option<Value> {
    (value.is_null() || value.is_number()).then(|| value.clone())
}

fn record(value: &Value) -> Option<Value> {
    value.is_object().then(|| value.clone())
}

fn array_of(value: &Value, each: fn(&Value) -> Option<Value>) -> Option<Value> {
    value
        .as_array()?
        .iter()
        .map(each)
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

fn strings(value: &Value) -> Option<Value> {
    array_of(value, string)
}

fn nullable_strings(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    strings(value)
}

fn empty_list() -> Value {
    Value::Array(Vec::new())
}

fn empty_record() -> Value {
    Value::Object(Map::new())
}

fn null() -> Value {
    Value::Null
}

/// `StepResultSchema`.
fn step_result(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("key", Field::Required(filled)),
            ("label", Field::Required(filled)),
            ("tone", Field::Default(|| Value::from("info"), string)),
            (
                "requiresComment",
                Field::Default(|| Value::Bool(false), boolean),
            ),
        ],
        false,
    )
}

/// `StepWatchSchema`, nullable.
fn watch(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    object(
        value,
        &[
            ("everyMinutes", Field::Required(number)),
            (
                "giveUpAfterHours",
                Field::Default(|| Value::from(168), number),
            ),
            ("neverGivesUp", Field::Optional(boolean)),
        ],
        false,
    )
}

/// `StepBriefPartSchema`, by its `show`.
fn brief_part(value: &Value) -> Option<Value> {
    match value.get("show").and_then(Value::as_str)? {
        "output" => object(
            value,
            &[
                ("show", Field::Required(string)),
                ("step", Field::Required(filled)),
            ],
            false,
        ),
        "comment" => object(
            value,
            &[
                ("show", Field::Required(string)),
                ("kind", Field::Optional(filled)),
                ("role", Field::Optional(filled)),
            ],
            false,
        ),
        "field" => object(
            value,
            &[
                ("show", Field::Required(string)),
                ("field", Field::Required(filled)),
            ],
            false,
        ),
        _ => None,
    }
}

/// `StepBriefSchema`, as the step view carries it: nullable.
fn brief(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    array_of(value, brief_part)
}

/// `ExportedStepSchema`.
fn step(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("id", Field::Required(filled)),
            ("position", Field::Required(number)),
            ("name", Field::Required(filled)),
            ("type", Field::Required(string)),
            ("entryAction", Field::Required(nullable_string)),
            ("instructionsSummary", Field::Required(nullable_string)),
            ("isTerminal", Field::Required(boolean)),
            ("planMode", Field::Required(boolean)),
            ("watch", Field::Default(null, watch)),
            (
                "results",
                Field::Required(|value| array_of(value, step_result)),
            ),
            ("moduleVersion", Field::Optional(nullable_number)),
            ("brief", Field::Optional(brief)),
            ("ownerRole", Field::Required(nullable_string)),
        ],
        false,
    )
}

/// `ExportedRouteSchema`.
fn route(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("fromStepId", Field::Required(filled)),
            ("resultKey", Field::Required(filled)),
            ("label", Field::Required(string)),
            ("tone", Field::Required(string)),
            ("target", Field::Required(filled)),
            ("position", Field::Required(number)),
            ("traversalLimit", Field::Optional(number)),
        ],
        false,
    )
}

/// `EntryRuleSchema`.
fn entry_rule(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("kind", Field::Required(filled)),
            ("field", Field::Optional(filled)),
            ("module", Field::Optional(filled)),
            ("moduleVersion", Field::Optional(number)),
            ("timeoutMs", Field::Optional(number)),
            ("types", Field::Optional(strings)),
            ("message", Field::Optional(filled)),
        ],
        false,
    )
}

/// `ExportedPipelineHeadSchema`.
fn head(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("name", Field::Required(filled)),
            ("icon", Field::Default(null, nullable_string)),
            ("entryStepId", Field::Required(nullable_string)),
            (
                "entryRules",
                Field::Default(empty_list, |value| array_of(value, entry_rule)),
            ),
        ],
        false,
    )
}

/// `ExportedBoardSchema`.
fn board(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("key", Field::Required(filled)),
            ("pipeline", Field::Required(head)),
            ("steps", Field::Required(|value| array_of(value, step))),
            ("routes", Field::Required(|value| array_of(value, route))),
        ],
        false,
    )
}

/// `ExportedModuleSchema`: the manifest and the tests as written, which no shipped template has.
fn module(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("slug", Field::Required(filled)),
            ("name", Field::Required(filled)),
            ("description", Field::Required(filled)),
            ("code", Field::Required(filled)),
            ("manifest", Field::Required(record)),
            ("originalScript", Field::Default(null, nullable_string)),
            (
                "tests",
                Field::Default(empty_list, |value| value.is_array().then(|| value.clone())),
            ),
            ("version", Field::Default(null, nullable_number)),
        ],
        false,
    )
}

/// `ActionResultSchema`.
fn action_result(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("key", Field::Required(string)),
            ("label", Field::Required(string)),
            ("meaning", Field::Required(string)),
        ],
        false,
    )
}

/// `ExportedActionSchema`.
fn action(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("action", Field::Required(filled)),
            ("description", Field::Default(|| Value::from(""), string)),
            (
                "results",
                Field::Required(|value| array_of(value, action_result)),
            ),
            ("fields", Field::Default(empty_record, record)),
            ("learningReview", Field::Optional(boolean)),
        ],
        false,
    )
}

/// `JsonSchemaDocumentSchema`: a boolean or an object, as written.
fn json_schema(value: &Value) -> Option<Value> {
    (value.is_boolean() || value.is_object()).then(|| value.clone())
}

/// `ExportedRoleSchema`.
fn role(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("slug", Field::Required(filled)),
            ("prompt", Field::Required(nullable_string)),
            (
                "schemasByAction",
                Field::Default(empty_record, |value| {
                    let fields = value.as_object()?;
                    let mut out = Map::new();
                    for (key, schema) in fields {
                        out.insert(key.clone(), json_schema(schema)?);
                    }
                    Some(Value::Object(out))
                }),
            ),
            (
                "actions",
                Field::Default(empty_list, |value| array_of(value, action)),
            ),
            ("allowedTools", Field::Default(null, nullable_strings)),
            ("backend", Field::Default(null, nullable_string)),
            ("model", Field::Default(null, nullable_string)),
        ],
        false,
    )
}

/// `SpecPropertySchema` (loose).
fn spec_property(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("type", Field::Required(string)),
            (
                "items",
                Field::Optional(|value| object(value, &[("type", Field::Required(string))], true)),
            ),
            ("enum", Field::Optional(strings)),
            ("title", Field::Optional(filled)),
            ("description", Field::Optional(filled)),
            ("x-eo-criteria", Field::Optional(boolean)),
            ("x-eo-criteria-offer", Field::Optional(boolean)),
            ("x-eo-added", Field::Optional(boolean)),
        ],
        true,
    )
}

/// `SpecShapeSchema` (loose).
fn spec_shape(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("type", Field::Default(|| Value::from("object"), string)),
            (
                "properties",
                Field::Default(empty_record, |value| {
                    let fields = value.as_object()?;
                    let mut out = Map::new();
                    for (key, property) in fields {
                        out.insert(key.clone(), spec_property(property)?);
                    }
                    Some(Value::Object(out))
                }),
            ),
            ("required", Field::Default(empty_list, strings)),
        ],
        true,
    )
}

/// `ExportedItemTypeSchema`.
fn item_type(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("packSlug", Field::Required(filled)),
            ("slug", Field::Required(filled)),
            ("label", Field::Required(filled)),
            ("plural", Field::Required(filled)),
            ("container", Field::Required(boolean)),
            ("specShape", Field::Required(spec_shape)),
            ("actionOverrides", Field::Default(empty_record, record)),
        ],
        false,
    )
}

/// `ExportedConnectorSchema`.
fn connector(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("slug", Field::Required(filled)),
            ("label", Field::Required(filled)),
            ("description", Field::Required(string)),
            ("mcpServer", Field::Default(null, nullable_string)),
        ],
        false,
    )
}

/// `ConnectorOAuthSchema`, nullable.
fn oauth(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    object(
        value,
        &[
            ("authorizeUrl", Field::Required(string)),
            ("tokenUrl", Field::Required(string)),
            ("clientId", Field::Required(string)),
            ("scopes", Field::Default(empty_list, strings)),
            ("tokenSecretName", Field::Required(string)),
        ],
        false,
    )
}

/// `ConnectorSetupSchema`, nullable.
fn connector_setup(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    object(
        value,
        &[
            ("label", Field::Required(string)),
            ("kind", Field::Required(string)),
            ("secretNames", Field::Default(empty_list, strings)),
            ("oauth", Field::Default(null, oauth)),
            ("sideEffects", Field::Optional(boolean)),
        ],
        false,
    )
}

/// `ExportedMcpServerSchema`.
fn mcp_server(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("name", Field::Required(filled)),
            ("description", Field::Required(string)),
            ("connector", Field::Default(null, connector_setup)),
        ],
        false,
    )
}

/// `ExportedVocabularySchema`.
fn vocabulary(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            (
                "types",
                Field::Default(empty_list, |value| {
                    array_of(value, |entry| {
                        object(
                            entry,
                            &[
                                ("type", Field::Required(filled)),
                                ("label", Field::Required(filled)),
                                ("plural", Field::Required(filled)),
                            ],
                            false,
                        )
                    })
                }),
            ),
            (
                "results",
                Field::Default(empty_list, |value| {
                    array_of(value, |entry| {
                        object(
                            entry,
                            &[
                                ("key", Field::Required(filled)),
                                ("label", Field::Required(filled)),
                            ],
                            false,
                        )
                    })
                }),
            ),
        ],
        false,
    )
}

/// `PreviewItemSchema`, nullable.
fn preview_item(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    object(
        value,
        &[
            ("title", Field::Required(filled)),
            ("type", Field::Required(filled)),
            ("body", Field::Default(|| Value::from(""), string)),
            ("spec", Field::Default(empty_record, record)),
        ],
        false,
    )
}

/// `TemplateBlankSchema`.
fn blank(value: &Value) -> Option<Value> {
    object(
        value,
        &[
            ("key", Field::Required(filled)),
            ("kind", Field::Required(string)),
            ("label", Field::Required(filled)),
            ("help", Field::Default(|| Value::from(""), string)),
            ("required", Field::Default(|| Value::Bool(true), boolean)),
            ("default", Field::Default(|| Value::from(""), string)),
            ("connector", Field::Default(null, nullable_string)),
        ],
        false,
    )
}

/// `PackTemplateSchema`, nullable.
fn template(value: &Value) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    object(
        value,
        &[
            ("slug", Field::Required(filled)),
            ("title", Field::Required(filled)),
            ("description", Field::Required(filled)),
            ("version", Field::Required(filled)),
            (
                "blanks",
                Field::Default(empty_list, |value| array_of(value, blank)),
            ),
            ("openingQuestion", Field::Optional(filled)),
        ],
        false,
    )
}

/// `PipelineExportSchema.safeParse(raw).data`, or `None` where the parse fails.
pub fn pipeline_export(raw: &Value) -> Option<Value> {
    object(
        raw,
        &[
            ("eoPipelineExport", Field::Required(positive_integer)),
            ("pipeline", Field::Required(head)),
            ("steps", Field::Required(|value| array_of(value, step))),
            ("routes", Field::Required(|value| array_of(value, route))),
            (
                "boards",
                Field::Default(empty_list, |value| array_of(value, board)),
            ),
            (
                "modules",
                Field::Default(empty_list, |value| array_of(value, module)),
            ),
            (
                "roles",
                Field::Default(empty_list, |value| array_of(value, role)),
            ),
            (
                "itemTypes",
                Field::Default(empty_list, |value| array_of(value, item_type)),
            ),
            (
                "connectors",
                Field::Default(empty_list, |value| array_of(value, connector)),
            ),
            (
                "mcpServers",
                Field::Default(empty_list, |value| array_of(value, mcp_server)),
            ),
            (
                "vocabulary",
                Field::Default(
                    || serde_json::json!({ "types": [], "results": [] }),
                    vocabulary,
                ),
            ),
            ("previewItem", Field::Default(null, preview_item)),
            ("template", Field::Default(null, template)),
        ],
        false,
    )
}

fn positive_integer(value: &Value) -> Option<Value> {
    value
        .as_f64()
        .filter(|number| number.fract() == 0.0 && *number > 0.0)
        .map(|_| value.clone())
}

/// `parseExport(JSON.stringify(raw))`'s answer as the history reads it: the document, or why
/// not. The refusals are the schema's own that `parseExport` names (a role asking for the admin
/// grant, a connector whose setup cannot be completed) and the newer format; any other parse
/// failure is "damaged".
pub fn parse_export(raw: &Value) -> Result<Value, String> {
    if let Some(roles) = raw.get("roles")
        && roles.is_array()
        && core_schemas_pipelineexport_rs::port::role_asking_for_admin_grant(
            serde_json::json!({ "roles": roles }),
        )
        .is_ok_and(|slug| !slug.is_null())
    {
        return Err("admin grant".into());
    }
    if let Some(Value::Array(servers)) = raw.get("mcpServers") {
        for server in servers {
            if let Some(setup) = server.get("connector")
                && setup.is_object()
                && core_schemas_connectors_rs::port::connector_setup_problems(setup.clone())
                    .is_ok_and(|problems| !problems.is_empty())
            {
                return Err("connector setup".into());
            }
        }
    }
    let Some(document) = pipeline_export(raw) else {
        return Err("That file is not a pipeline export, or it is damaged.".into());
    };
    let version = document["eoPipelineExport"].as_f64().unwrap_or(0.0);
    if version > PIPELINE_EXPORT_VERSION as f64 {
        return Err("newer format".into());
    }
    Ok(document)
}
