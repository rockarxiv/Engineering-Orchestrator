//! `PipelineExportSchema` (`packages/core/src/schemas/pipelineExport.ts`) and `parseExport`
//! (`modules/pipelineTransfer.ts`): the text of a pipeline export read as zod reads it, or refused
//! in `parseExport`'s words.
//!
//! The schema is a [`zod::Node`] tree mirroring it field by field, read by R4's zod reader, so a
//! parsed document carries each schema's own keys in its own order with its defaults filled in,
//! which is what an import stores. What the tree cannot say is read beside it: a module's
//! manifest (`ModuleManifestSchema`, C5's reader), a test case's trimmed description, a record
//! whose keys may not be empty, and the schema's own refinement (a role asking for the admin
//! grant, a connector whose setup cannot be completed), which zod runs only where no issue
//! before it aborts.
//!
//! Where zod takes a value somewhere the reader does not follow ([`zod::Unread`]), or a
//! malformed action definition's fields are ones only ajv can judge, the answer is
//! [`Parsed::Unjudged`] and the channel is the backend's.

use serde_json::{Map, Value, json};

use crate::core::channels::pipelines::payload::{
    action_draft, array, brief, defaulted, entry_rules, literal, non_empty, nullable, number,
    object, one_of, optional, positive_int, step_result, string, tone, watch,
};
use crate::core::output_schemas::zod::{self, Check, Node, NumberCheck};
use crate::ported::agents_writes::Carried;
use crate::ported::js_trim;

/// `PIPELINE_EXPORT_VERSION`.
pub const PIPELINE_EXPORT_VERSION: i64 = 17;

/// `ADMIN_GRANT_REFUSAL`.
pub const ADMIN_GRANT_REFUSAL: &str =
    "This pack asks for admin tools. EO does not allow that from a pack.";

/// `CONNECTOR_SETUP_REFUSAL`.
const CONNECTOR_SETUP_REFUSAL: &str = "This pack ships a connector EO could not set up.";

const DAMAGED: &str = "That file is not a pipeline export, or it is damaged.";
const NOT_JSON: &str = "That file is not a pipeline export — it is not readable as JSON.";

/// What `parseExport` makes of a text.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    /// `{ ok: true, document }`: the document as zod's parse leaves it.
    Document(Value),
    /// `{ ok: false, reason }`.
    Refused(String),
    /// Not read here: the backend's to answer.
    Unjudged,
}

fn record(value: Node) -> Node {
    Node::Record(Box::new(value))
}

fn loose(shape: Vec<(&str, Node)>) -> Node {
    Node::Loose(
        shape
            .into_iter()
            .map(|(key, node)| (key.to_owned(), node))
            .collect(),
    )
}

/// `ExportedPipelineHeadSchema`.
fn head() -> Node {
    object(vec![
        ("name", non_empty()),
        ("icon", defaulted(nullable(string()), Value::Null)),
        ("entryStepId", nullable(string())),
        ("entryRules", defaulted(entry_rules(), json!([]))),
    ])
}

/// `ExportedStepSchema`: the step view without what is this installation's, in the view's order,
/// then the kind of agent it names.
fn step() -> Node {
    object(vec![
        ("id", string()),
        ("position", number()),
        ("name", string()),
        ("type", one_of(&["agent", "user", "builtin", "module"])),
        ("entryAction", nullable(string())),
        ("instructionsSummary", nullable(string())),
        ("isTerminal", Node::Boolean),
        ("planMode", Node::Boolean),
        ("watch", defaulted(nullable(watch()), Value::Null)),
        ("results", defaulted(array(step_result()), json!([]))),
        ("moduleVersion", optional(nullable(positive_int()))),
        ("brief", optional(brief())),
        ("ownerRole", nullable(string())),
    ])
}

/// `ExportedRouteSchema`.
fn route() -> Node {
    object(vec![
        ("fromStepId", string()),
        ("resultKey", string()),
        ("label", string()),
        ("tone", tone()),
        ("target", string()),
        ("position", number()),
        (
            "traversalLimit",
            optional(Node::Number(vec![NumberCheck::Int, NumberCheck::Gte(1.0)])),
        ),
    ])
}

/// `ExportedBoardSchema`.
fn board() -> Node {
    object(vec![
        ("key", non_empty()),
        ("pipeline", head()),
        ("steps", array(step())),
        ("routes", array(route())),
    ])
}

/// `ExportedModuleSchema`, its manifest and its cases' own checks read by [`modules_read`].
fn module() -> Node {
    object(vec![
        ("slug", non_empty()),
        ("name", non_empty()),
        ("description", non_empty()),
        ("code", non_empty()),
        ("manifest", Node::Unknown),
        ("originalScript", defaulted(nullable(string()), Value::Null)),
        (
            "tests",
            defaulted(
                array(object(vec![
                    ("description", string()),
                    ("source", string()),
                ])),
                json!([]),
            ),
        ),
        ("version", defaulted(nullable(positive_int()), Value::Null)),
    ])
}

/// `ExportedActionSchema`.
fn action() -> Node {
    object(vec![
        ("action", non_empty()),
        ("description", defaulted(string(), json!(""))),
        (
            "results",
            array(object(vec![
                ("key", string()),
                ("label", string()),
                ("meaning", string()),
            ])),
        ),
        ("fields", defaulted(record(Node::Unknown), json!({}))),
        ("learningReview", optional(Node::Boolean)),
    ])
}

/// `ExportedRoleSchema`.
fn role() -> Node {
    object(vec![
        ("slug", non_empty()),
        ("prompt", nullable(string())),
        (
            "schemasByAction",
            defaulted(
                // `JsonSchemaDocumentSchema`: a boolean, or an object as written.
                record(Node::AnyOf(vec![Node::Boolean, record(Node::Unknown)])),
                json!({}),
            ),
        ),
        ("actions", defaulted(array(action()), json!([]))),
        (
            "allowedTools",
            defaulted(nullable(array(string())), Value::Null),
        ),
        ("backend", defaulted(nullable(string()), Value::Null)),
        ("model", defaulted(nullable(string()), Value::Null)),
    ])
}

/// `SpecPropertySchema`.
fn spec_property() -> Node {
    loose(vec![
        ("type", one_of(&["string", "number", "boolean", "array"])),
        ("items", optional(loose(vec![("type", string())]))),
        (
            "enum",
            optional(Node::Array(Box::new(string()), vec![Check::Min(1.0)])),
        ),
        ("title", optional(non_empty())),
        ("description", optional(non_empty())),
        ("x-eo-criteria", optional(Node::Boolean)),
        ("x-eo-criteria-offer", optional(Node::Boolean)),
        ("x-eo-added", optional(Node::Boolean)),
    ])
}

/// `SpecShapeSchema`.
fn spec_shape() -> Node {
    loose(vec![
        ("type", defaulted(literal("object"), json!("object"))),
        ("properties", defaulted(record(spec_property()), json!({}))),
        ("required", defaulted(array(non_empty()), json!([]))),
    ])
}

/// `ExportedItemTypeSchema`.
fn item_type() -> Node {
    object(vec![
        ("packSlug", non_empty()),
        ("slug", non_empty()),
        ("label", non_empty()),
        ("plural", non_empty()),
        ("container", Node::Boolean),
        ("specShape", spec_shape()),
        (
            "actionOverrides",
            defaulted(
                record(object(vec![
                    ("schema", non_empty()),
                    ("resultKey", non_empty()),
                    ("poster", non_empty()),
                ])),
                json!({}),
            ),
        ),
    ])
}

/// `ConnectorSetupSchema`.
fn connector_setup() -> Node {
    object(vec![
        ("label", string()),
        ("kind", one_of(&["token", "oauth", "none"])),
        ("secretNames", defaulted(array(string()), json!([]))),
        (
            "oauth",
            defaulted(
                nullable(object(vec![
                    ("authorizeUrl", string()),
                    ("tokenUrl", string()),
                    ("clientId", string()),
                    ("scopes", defaulted(array(string()), json!([]))),
                    ("tokenSecretName", string()),
                ])),
                Value::Null,
            ),
        ),
        ("sideEffects", optional(Node::Boolean)),
    ])
}

/// `toConnector(stored)` (`db/repos/mcpServersRepo.ts`): a stored setup as
/// `ConnectorSetupSchema` reads it, or null where it does not.
pub(super) fn connector_setup_read(stored: &Value) -> Value {
    match zod::parse(&connector_setup(), stored) {
        Ok(Ok(read)) => read,
        _ => Value::Null,
    }
}

/// `PackTemplateSchema`.
fn template() -> Node {
    object(vec![
        ("slug", non_empty()),
        ("title", non_empty()),
        ("description", non_empty()),
        ("version", non_empty()),
        (
            "blanks",
            defaulted(
                array(object(vec![
                    ("key", non_empty()),
                    (
                        "kind",
                        one_of(&["folder", "schedule", "keyPrefix", "connector", "stepInput"]),
                    ),
                    ("label", non_empty()),
                    ("help", defaulted(string(), json!(""))),
                    ("required", defaulted(Node::Boolean, json!(true))),
                    ("default", defaulted(string(), json!(""))),
                    ("connector", defaulted(nullable(string()), Value::Null)),
                ])),
                json!([]),
            ),
        ),
        ("openingQuestion", optional(non_empty())),
    ])
}

/// `PipelineExportSchema`, short of its refinement.
fn pipeline_export() -> Node {
    object(vec![
        ("eoPipelineExport", positive_int()),
        ("pipeline", head()),
        ("steps", array(step())),
        ("routes", array(route())),
        ("boards", defaulted(array(board()), json!([]))),
        ("modules", defaulted(array(module()), json!([]))),
        ("roles", defaulted(array(role()), json!([]))),
        ("itemTypes", defaulted(array(item_type()), json!([]))),
        (
            "connectors",
            defaulted(
                array(object(vec![
                    ("slug", non_empty()),
                    ("label", non_empty()),
                    ("description", string()),
                    ("mcpServer", defaulted(nullable(string()), Value::Null)),
                ])),
                json!([]),
            ),
        ),
        (
            "mcpServers",
            defaulted(
                array(object(vec![
                    ("name", non_empty()),
                    ("description", string()),
                    (
                        "connector",
                        defaulted(nullable(connector_setup()), Value::Null),
                    ),
                ])),
                json!([]),
            ),
        ),
        (
            "vocabulary",
            defaulted(
                object(vec![
                    (
                        "types",
                        defaulted(
                            array(object(vec![
                                ("type", non_empty()),
                                ("label", non_empty()),
                                ("plural", non_empty()),
                            ])),
                            json!([]),
                        ),
                    ),
                    (
                        "results",
                        defaulted(
                            array(object(vec![("key", non_empty()), ("label", non_empty())])),
                            json!([]),
                        ),
                    ),
                ]),
                json!({ "types": [], "results": [] }),
            ),
        ),
        (
            "previewItem",
            defaulted(
                nullable(object(vec![
                    ("title", non_empty()),
                    ("type", non_empty()),
                    ("body", defaulted(string(), json!(""))),
                    ("spec", defaulted(record(Node::Unknown), json!({}))),
                ])),
                Value::Null,
            ),
        ),
        ("template", defaulted(nullable(template()), Value::Null)),
    ])
}

/// One issue of the parse: where, and whether zod's checks after it still run (`continue`).
struct Found {
    path: Vec<Value>,
    aborts: bool,
}

/// An issue of a length or range check, which zod carries on past; any other aborts.
fn aborts(message: &str) -> bool {
    !(message.starts_with("Too small") || message.starts_with("Too big"))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A record whose key schema is `z.string().min(1)` holding an empty key: an issue at that key.
fn empty_keys(parsed: &Value, found: &mut Vec<Found>) {
    let mut look = |record: &Value, path: Vec<Value>| {
        if record
            .as_object()
            .is_some_and(|fields| fields.contains_key(""))
        {
            let mut path = path;
            path.push(json!(""));
            found.push(Found { path, aborts: true });
        }
    };
    for (index, role) in list(&parsed["roles"]).iter().enumerate() {
        look(
            &role["schemasByAction"],
            vec![json!("roles"), json!(index), json!("schemasByAction")],
        );
    }
    for (index, kind) in list(&parsed["itemTypes"]).iter().enumerate() {
        look(
            &kind["specShape"]["properties"],
            vec![
                json!("itemTypes"),
                json!(index),
                json!("specShape"),
                json!("properties"),
            ],
        );
        look(
            &kind["actionOverrides"],
            vec![json!("itemTypes"), json!(index), json!("actionOverrides")],
        );
    }
}

/// Each module's manifest as `ModuleManifestSchema` leaves it and each case as
/// `ModuleTestCaseInputSchema` does (its description trimmed), written back in place.
fn modules_read(raw: &Value, parsed: &mut Value, found: &mut Vec<Found>) {
    let Some(modules) = parsed.get_mut("modules").and_then(Value::as_array_mut) else {
        return;
    };
    for (index, module) in modules.iter_mut().enumerate() {
        let Some(module) = module.as_object_mut() else {
            continue;
        };
        let written = raw["modules"][index].get("manifest");
        match crate::core::roles::module_manifest::parse_given(written) {
            Ok(manifest) => {
                module.insert("manifest".into(), manifest);
            }
            Err(issues) => found.extend(issues.into_iter().map(|issue| {
                let mut path = vec![json!("modules"), json!(index), json!("manifest")];
                path.extend(issue.path.into_iter().map(Value::from));
                Found {
                    path,
                    aborts: aborts(&issue.message),
                }
            })),
        }
        let Some(tests) = module.get_mut("tests").and_then(Value::as_array_mut) else {
            continue;
        };
        for (at, test) in tests.iter_mut().enumerate() {
            let place = |key: &str| Found {
                path: vec![
                    json!("modules"),
                    json!(index),
                    json!("tests"),
                    json!(at),
                    json!(key),
                ],
                aborts: false,
            };
            if let Some(description) = test["description"].as_str() {
                let trimmed = js_trim(description).to_owned();
                if trimmed.is_empty() {
                    found.push(place("description"));
                }
                test["description"] = Value::String(trimmed);
            }
            if test["source"].as_str().is_some_and(str::is_empty) {
                found.push(place("source"));
            }
        }
    }
}

/// The schema's refinement over what was read: a role asking for the admin grant, then the first
/// thing wrong with a connector's setup, each in the words `parseExport` answers with.
fn refined(parsed: &Value) -> Result<(bool, Option<String>), String> {
    let mut admin = false;
    for role in list(&parsed["roles"]) {
        if let Some(allowed) = role["allowedTools"].as_array() {
            let allowed: Vec<String> = allowed
                .iter()
                .filter_map(|tool| tool.as_str().map(str::to_owned))
                .collect();
            if core_agent_capabilities_rs::port::names_admin_server(allowed)? {
                admin = true;
            }
        }
    }
    let mut connector = None;
    for server in list(&parsed["mcpServers"]) {
        if server["connector"].is_null() || connector.is_some() {
            continue;
        }
        let problems = core_schemas_connectors_rs::port::connector_setup_problems(
            server["connector"].clone(),
        )?;
        if let Some(problem) = problems.first() {
            connector = Some(format!("{CONNECTOR_SETUP_REFUSAL} {problem}"));
        }
    }
    Ok((admin, connector))
}

/// What a carried action is refused for, as [`malformed_action_refusal`] words it; `None` where
/// only ajv can say.
fn draft_problems(carried: &Map<String, Value>, slug: &str) -> Option<Vec<String>> {
    let mut draft = carried.clone();
    draft.insert("role".into(), json!(slug));
    let read = match zod::parse(&action_draft(), &Value::Object(draft)) {
        Ok(Ok(read)) => read,
        Ok(Err(issues)) => {
            return Some(
                issues
                    .into_iter()
                    .map(|issue| {
                        let path = if issue.path.is_empty() {
                            "(root)".to_owned()
                        } else {
                            issue
                                .path
                                .iter()
                                .map(|part| match part {
                                    Value::String(text) => text.clone(),
                                    other => other.to_string(),
                                })
                                .collect::<Vec<_>>()
                                .join(".")
                        };
                        format!("{path}: {}", issue.message)
                    })
                    .collect(),
            );
        }
        Err(zod::Unread) => return None,
    };
    let carried = Carried {
        role: slug,
        action: read["action"].as_str().unwrap_or_default(),
        description: read["description"].as_str().unwrap_or_default(),
        results: list(&read["results"])
            .iter()
            .map(|result| {
                let text = |key: &str| result[key].as_str().unwrap_or_default().to_owned();
                (text("key"), text("label"), text("meaning"))
            })
            .collect(),
        fields: read["fields"].as_object().cloned().unwrap_or_default(),
        learning_review: read["learningReview"].as_bool(),
    };
    carried.judged_here().then(|| carried.problems())
}

/// `malformedActionRefusal(raw, paths)`: the role and the action of the first issue inside an
/// action definition, with what the save's rules say of it. `Ok(None)` where no issue is inside
/// one; `Err(())` where only the backend can word it.
fn malformed_action_refusal(raw: &Value, found: &[Found]) -> Result<Option<String>, ()> {
    for issue in found {
        let (
            Some(Value::String(roles)),
            Some(role_index),
            Some(Value::String(actions)),
            Some(action_index),
        ) = (
            issue.path.first(),
            issue.path.get(1).and_then(Value::as_u64),
            issue.path.get(2),
            issue.path.get(3).and_then(Value::as_u64),
        )
        else {
            continue;
        };
        if roles != "roles" || actions != "actions" {
            continue;
        }
        let Some(role) = raw["roles"]
            .as_array()
            .and_then(|roles| roles.get(usize::try_from(role_index).ok()?))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let (Some(Value::String(slug)), Some(Value::Array(carried))) =
            (role.get("slug"), role.get("actions"))
        else {
            continue;
        };
        if slug.is_empty() {
            continue;
        }
        let named = usize::try_from(action_index)
            .ok()
            .and_then(|index| carried.get(index))
            .and_then(Value::as_object)
            .and_then(|carried| match carried.get("action") {
                Some(Value::String(action)) if !action.is_empty() => Some((carried, action)),
                _ => None,
            });
        let Some((carried, action)) = named else {
            return Ok(Some(format!(
                "The {slug} role carries an action definition with no action name, so it cannot be defined."
            )));
        };
        let problems = draft_problems(carried, slug).ok_or(())?;
        let why = if problems.is_empty() {
            let within: Vec<String> = issue.path[4..]
                .iter()
                .map(|part| match part {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect();
            format!("its {} is not what a definition holds.", within.join("."))
        } else {
            problems.join(" ")
        };
        return Ok(Some(format!(
            "The {slug} role's \"{action}\" action cannot be defined: {why}"
        )));
    }
    Ok(None)
}

/// `PipelineExportSchema.safeParse(raw)`: `Some(Some(document))` where it succeeds, `Some(None)`
/// where it fails, and `None` where this cannot judge. The one reading of the schema, which B2's
/// template history and the gallery's cards read too (`boot/templates/export.rs`).
pub fn safe_parse(raw: &Value) -> Option<Option<Value>> {
    match read_document(raw) {
        Err(()) => None,
        Ok(Ok(parsed)) => Some(Some(parsed)),
        Ok(Err(_)) => Some(None),
    }
}

/// `PipelineExportSchema.safeParse(raw)` and what `parseExport` answers of it.
pub fn parse_document(raw: &Value) -> Parsed {
    let parsed = match read_document(raw) {
        Err(()) => return Parsed::Unjudged,
        Ok(Err(refused)) => return Parsed::Refused(refused),
        Ok(Ok(parsed)) => parsed,
    };
    let format = parsed["eoPipelineExport"].as_f64().unwrap_or(0.0);
    #[allow(clippy::cast_precision_loss)]
    if format > PIPELINE_EXPORT_VERSION as f64 {
        return Parsed::Refused(format!(
            "That pipeline was exported by a newer version of EO (format {}, this build reads {PIPELINE_EXPORT_VERSION}). Update EO and try again.",
            eo_js::number_to_string(format)
        ));
    }
    Parsed::Document(parsed)
}

/// The schema's parse with its refinements: the document, the refusal `parseExport` words for a
/// failure, or `Err(())` where this cannot judge.
fn read_document(raw: &Value) -> Result<Result<Value, String>, ()> {
    let Ok((value, issues)) = zod::parse_keeping(&pipeline_export(), raw) else {
        return Err(());
    };
    let mut found: Vec<Found> = issues
        .into_iter()
        .map(|issue| Found {
            aborts: aborts(&issue.message),
            path: issue.path,
        })
        .collect();
    let mut parsed = value.unwrap_or(Value::Null);
    empty_keys(&parsed, &mut found);
    modules_read(raw, &mut parsed, &mut found);
    // zod runs the refinement unless an issue before it aborts.
    let (admin, connector) = if found.iter().any(|issue| issue.aborts) {
        (false, None)
    } else {
        refined(&parsed).map_err(|_| ())?
    };
    if admin {
        return Ok(Err(ADMIN_GRANT_REFUSAL.to_owned()));
    }
    if let Some(connector) = connector {
        return Ok(Err(connector));
    }
    if !found.is_empty() {
        return Ok(Err(
            malformed_action_refusal(raw, &found)?.unwrap_or_else(|| DAMAGED.to_owned())
        ));
    }
    Ok(Ok(parsed))
}

/// `parseExport(text)`.
pub fn parse_export(text: &str) -> Parsed {
    match serde_json::from_str::<Value>(text) {
        Ok(raw) => parse_document(&raw),
        Err(_) => Parsed::Refused(NOT_JSON.to_owned()),
    }
}
