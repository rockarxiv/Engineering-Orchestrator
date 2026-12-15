//! The contract's payloads for the save path's channels (`packages/core/src/ipc.ts`,
//! `ipc-schemas.ts`), as zod reads them: [`zod::Node`] trees mirroring each schema field by field,
//! read by R4's zod reader, so a payload is refused in zod 4's words and order and a parsed one
//! carries zod's defaults (`workspaceMode`, `inputs`, `results`, …) and leaves out what the
//! schema leaves optional (a step's `watch` and `brief`, a route's `traversalLimit`), which the
//! save reads as "keep".

use serde_json::{Value, json};

use crate::core::output_schemas::zod::{Check, Node, NumberCheck, Unread, parse_payload};

pub(crate) fn string() -> Node {
    Node::String(Vec::new())
}

pub(crate) fn non_empty() -> Node {
    Node::String(vec![Check::Min(1.0)])
}

pub(crate) fn number() -> Node {
    Node::Number(Vec::new())
}

/// `z.number().int().positive()`.
pub(crate) fn positive_int() -> Node {
    Node::Number(vec![NumberCheck::Int, NumberCheck::Gt(0.0)])
}

pub(crate) fn optional(inner: Node) -> Node {
    Node::Optional(Box::new(inner))
}

pub(crate) fn nullable(inner: Node) -> Node {
    Node::Nullable(Box::new(inner))
}

pub(crate) fn defaulted(inner: Node, value: Value) -> Node {
    Node::Default(Box::new(inner), value)
}

pub(crate) fn array(element: Node) -> Node {
    Node::Array(Box::new(element), Vec::new())
}

pub(crate) fn one_of(values: &[&str]) -> Node {
    Node::Enum(values.iter().map(|value| json!(value)).collect())
}

pub(crate) fn literal(value: &str) -> Node {
    Node::Literal(vec![json!(value)])
}

pub(crate) fn object(shape: Vec<(&str, Node)>) -> Node {
    Node::Object(
        shape
            .into_iter()
            .map(|(key, node)| (key.to_owned(), node))
            .collect(),
    )
}

/// `ResultToneSchema`.
pub(crate) fn tone() -> Node {
    one_of(&["success", "warning", "info", "danger"])
}

/// `StepWatchSchema`.
pub(crate) fn watch() -> Node {
    object(vec![
        ("everyMinutes", number()),
        ("giveUpAfterHours", defaulted(number(), json!(168))),
        ("neverGivesUp", optional(Node::Boolean)),
    ])
}

/// `StepBriefSchema`.
pub(crate) fn brief() -> Node {
    array(Node::Union {
        discriminator: "show".to_owned(),
        options: vec![
            object(vec![("show", literal("output")), ("step", non_empty())]),
            object(vec![
                ("show", literal("comment")),
                ("kind", optional(non_empty())),
                ("role", optional(non_empty())),
            ]),
            object(vec![("show", literal("field")), ("field", non_empty())]),
        ],
    })
}

/// `StepResultSchema`.
pub(crate) fn step_result() -> Node {
    object(vec![
        ("key", non_empty()),
        ("label", non_empty()),
        ("tone", defaulted(tone(), json!("info"))),
        ("requiresComment", defaulted(Node::Boolean, json!(false))),
    ])
}

/// `PipelineStepSaveSchema`: the view's fields, `watch` and `brief` optional in their places.
fn step() -> Node {
    object(vec![
        ("id", string()),
        ("pipelineId", string()),
        ("position", number()),
        ("name", string()),
        ("type", one_of(&["agent", "user", "builtin", "module"])),
        ("agentId", defaulted(nullable(string()), Value::Null)),
        ("entryAction", nullable(string())),
        ("instructionsSummary", nullable(string())),
        ("isTerminal", Node::Boolean),
        ("planMode", Node::Boolean),
        (
            "workspaceMode",
            defaulted(one_of(&["isolated", "read"]), json!("isolated")),
        ),
        ("workspaceId", defaulted(nullable(string()), Value::Null)),
        (
            "inputs",
            defaulted(
                Node::Record(Box::new(Node::AnyOf(vec![
                    string(),
                    number(),
                    Node::Boolean,
                ]))),
                json!({}),
            ),
        ),
        (
            "timeoutMs",
            defaulted(nullable(positive_int()), Value::Null),
        ),
        ("watch", optional(nullable(watch()))),
        ("results", defaulted(array(step_result()), json!([]))),
        (
            "moduleVersion",
            defaulted(nullable(positive_int()), Value::Null),
        ),
        ("brief", optional(nullable(brief()))),
    ])
}

/// `StepRouteSaveSchema`.
fn route() -> Node {
    object(vec![
        ("id", string()),
        ("pipelineId", string()),
        ("fromStepId", string()),
        ("resultKey", string()),
        ("label", string()),
        ("tone", tone()),
        ("target", string()),
        ("position", number()),
        (
            "traversalLimit",
            optional(nullable(Node::Number(vec![
                NumberCheck::Int,
                NumberCheck::Gte(1.0),
            ]))),
        ),
    ])
}

/// `EntryRulesSchema`.
pub(crate) fn entry_rules() -> Node {
    array(object(vec![
        ("kind", non_empty()),
        ("field", optional(non_empty())),
        ("module", optional(non_empty())),
        ("moduleVersion", optional(positive_int())),
        ("timeoutMs", optional(positive_int())),
        (
            "types",
            optional(Node::Array(Box::new(non_empty()), vec![Check::Min(1.0)])),
        ),
        ("message", optional(non_empty())),
    ]))
}

/// `ActionDefinitionDraftSchema`.
pub(crate) fn action_draft() -> Node {
    object(vec![
        ("role", string()),
        ("action", string()),
        ("description", defaulted(string(), json!(""))),
        (
            "results",
            array(object(vec![
                ("key", string()),
                ("label", defaulted(string(), json!(""))),
                ("meaning", defaulted(string(), json!(""))),
            ])),
        ),
        (
            "fields",
            defaulted(Node::Record(Box::new(Node::Unknown)), json!({})),
        ),
        ("learningReview", optional(Node::Boolean)),
    ])
}

/// `PipelineSaveInputSchema`.
fn save() -> Node {
    object(vec![
        ("pipelineId", string()),
        ("steps", array(step())),
        ("routes", array(route())),
        ("entryStepId", nullable(string())),
        ("entryRules", optional(entry_rules())),
        ("restoredFrom", optional(positive_int())),
        ("actions", optional(array(action_draft()))),
    ])
}

/// `pipeline:validate`'s payload.
fn validate() -> Node {
    object(vec![
        ("pipelineId", string()),
        ("steps", array(step())),
        ("routes", array(route())),
        ("entryStepId", nullable(string())),
        ("entryRules", optional(entry_rules())),
        ("actions", optional(array(action_draft()))),
    ])
}

/// `pipeline:versions`' payload.
fn versions() -> Node {
    object(vec![
        ("pipelineId", string()),
        ("from", optional(positive_int())),
        ("to", optional(positive_int())),
        ("graph", optional(positive_int())),
    ])
}

/// `pipeline:moveStepItems`' payload.
fn move_step_items() -> Node {
    object(vec![("fromStepId", string()), ("toStepId", string())])
}

/// `z.object({ pipelineId: z.string().min(1) })`: `pipeline:updateConflict`,
/// `pipeline:templateStatus` and `pipeline:keepOwnVersion`.
fn pipeline_named() -> Node {
    object(vec![("pipelineId", non_empty())])
}

/// `record:resolveUpdateConflict`'s payload: the device, the resolution, and a published draft's
/// chat, graph (as `pipeline:save` reads one) and template step ids.
fn record_resolve() -> Node {
    object(vec![
        ("deviceId", non_empty()),
        ("pipelineId", non_empty()),
        ("resolution", one_of(&["published", "kept"])),
        ("chatId", defaulted(nullable(string()), Value::Null)),
        (
            "graph",
            defaulted(
                nullable(object(vec![
                    ("steps", array(step())),
                    ("routes", array(route())),
                    ("entryStepId", nullable(string())),
                    ("entryRules", optional(entry_rules())),
                ])),
                Value::Null,
            ),
        ),
        (
            "templateStepIds",
            defaulted(
                Node::KeyedRecord(vec![Check::Min(1.0)], Box::new(non_empty())),
                json!({}),
            ),
        ),
    ])
}

/// `roleActions:inspect`'s payload.
fn role_action() -> Node {
    object(vec![("role", string()), ("action", string())])
}

/// What a payload read as its channel's schema comes to: the value zod hands the handler, or the
/// messages it refuses with; [`Unread`] where zod would go somewhere the reader does not follow,
/// which the backend reads.
pub type Parsed = Result<Result<Value, Vec<String>>, Unread>;

/// `channel`'s payload read as its schema, or `None` for a channel not read here.
pub fn parse(channel: &str, payload: Option<&Value>) -> Option<Parsed> {
    let schema = match channel {
        "pipeline:save" => save(),
        "pipeline:validate" => validate(),
        "pipeline:versions" => versions(),
        "pipeline:moveStepItems" => move_step_items(),
        "pipeline:updateConflict"
        | "pipeline:templateStatus"
        | "pipeline:keepOwnVersion"
        | "record:updateConflict"
        | "record:templateStatus" => pipeline_named(),
        "record:resolveUpdateConflict" => record_resolve(),
        "roleActions:inspect" => role_action(),
        _ => return None,
    };
    Some(parse_payload(&schema, payload))
}
