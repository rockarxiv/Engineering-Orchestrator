//! The request schemas of the record's channels (`packages/core/src/ipc.ts`) and of a queued
//! command (`RecordCommandSchema`, `packages/core/src/record.ts`), each as the contract writes it.

use serde_json::{Value, json};

use super::shape::{Least, Shape, list, nullable, optional, or, or_null};
use crate::ported::expected;

fn text() -> Shape {
    Shape::Text
}

fn count() -> Shape {
    Shape::Int(Least::Zero, None)
}

fn object(keys: Vec<(&'static str, Shape)>) -> Shape {
    Shape::Object(keys)
}

/// `z.string().min(1)`, the device the server's door stamped.
fn device() -> (&'static str, Shape) {
    ("deviceId", Shape::Filled)
}

/// `RecordCursorSchema.default({ ts: 0, id: "" })`.
fn cursor() -> Shape {
    or(
        object(vec![
            ("ts", or(Shape::Number(Least::Zero), || json!(0))),
            ("id", or(text(), || json!(""))),
        ]),
        || json!({ "ts": 0, "id": "" }),
    )
}

/// `z.number().int().positive().max(1000).default(500)`.
fn limit() -> Shape {
    or(Shape::Int(Least::AboveZero, Some(1000)), || json!(500))
}

/// The lists `record:changes` pages, in `RecordCursorsSchema`'s order.
pub const LISTS: [&str; 17] = [
    "items",
    "transitions",
    "comments",
    "runs",
    "runEvents",
    "attachments",
    "attachmentRemovals",
    "projects",
    "itemTypes",
    "pipelines",
    "agents",
    "publishedSections",
    "pins",
    "mentions",
    "watches",
    "memories",
    "skills",
];

fn empty_cursors() -> Value {
    Value::Object(
        LISTS
            .iter()
            .map(|list| {
                let empty = if *list == "runEvents" {
                    json!({ "ts": 0, "runId": "", "seq": -1 })
                } else {
                    json!({ "ts": 0, "id": "" })
                };
                ((*list).to_owned(), empty)
            })
            .collect(),
    )
}

pub fn renew() -> Shape {
    object(vec![
        device(),
        ("itemIds", list(text())),
        ("releaseOthers", or(Shape::Flag, || json!(false))),
    ])
}

pub fn release() -> Shape {
    object(vec![device(), ("itemId", text())])
}

pub fn spend() -> Shape {
    object(vec![
        ("personId", text()),
        ("since", Shape::Number(Least::Any)),
    ])
}

pub fn attachment() -> Shape {
    object(vec![("attachmentId", text())])
}

pub fn messages() -> Shape {
    object(vec![device(), ("cursor", cursor()), ("limit", limit())])
}

pub fn changes() -> Shape {
    let cursors = LISTS
        .iter()
        .map(|list| {
            let shape = if *list == "runEvents" {
                or(
                    object(vec![
                        ("ts", or(Shape::Number(Least::Zero), || json!(0))),
                        ("runId", or(text(), || json!(""))),
                        ("seq", or(Shape::Int(Least::Any, None), || json!(-1))),
                    ]),
                    || json!({ "ts": 0, "runId": "", "seq": -1 }),
                )
            } else {
                cursor()
            };
            (*list, shape)
        })
        .collect();
    object(vec![
        ("cursors", or(object(cursors), empty_cursors)),
        ("limit", limit()),
        ("within", or_null(text())),
    ])
}

pub fn apply() -> Shape {
    object(vec![
        device(),
        ("commands", Shape::List(Box::new(command()), Some(200))),
    ])
}

/// `z.preprocess(parseStoredCommentOptions, z.array(CommentOptionSchema).nullable())`: the
/// options a comment's row would read back, so one a later build wrote is dropped, not refused.
fn stored_options(value: Option<&Value>, _: &mut Vec<String>) -> Option<Value> {
    Some(crate::ported::items_writes::stored_options(
        value.unwrap_or(&Value::Null),
    ))
}

/// `z.array(CommentOptionSchema).nullable().optional()`: a message's options as it is sent with
/// them. An entry the schema refuses is refused here as a whole, in fewer words than zod's.
fn sent_options(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        None => None,
        Some(Value::Null) => Some(Value::Null),
        Some(Value::Array(options)) => {
            let kept = crate::ported::items_writes::stored_options(&Value::Array(options.clone()));
            if kept.as_array().map(Vec::len) != Some(options.len()) {
                issues.push("Invalid input".into());
                return None;
            }
            Some(kept)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// `RecordMemoryConsolidationsRequestSchema` (`packages/core/src/memory.ts`).
pub fn memory_consolidations() -> Shape {
    object(vec![
        (
            "scope",
            object(vec![
                ("kind", Shape::OneOf(&["project", "workspace", "container"])),
                ("id", Shape::Filled),
            ]),
        ),
        (
            "before",
            optional(object(vec![
                ("startedAt", Shape::Number(Least::Any)),
                ("id", text()),
            ])),
        ),
        ("limit", optional(Shape::Int(Least::AboveZero, Some(200)))),
    ])
}

/// `record:updateConflictChat`'s request (W8 LB-3).
pub fn update_conflict_chat() -> Shape {
    object(vec![
        ("conflictId", Shape::Filled),
        ("answeringDeviceId", nullable(text())),
        ("commentId", nullable(text())),
    ])
}

/// `record:restoreSkillVersion`'s request.
pub fn restore_skill_version() -> Shape {
    object(vec![
        ("deviceId", Shape::Filled),
        ("skillId", Shape::Filled),
        ("versionId", Shape::Filled),
        ("agentId", or_null(Shape::Custom(agent_id))),
        (
            "content",
            or_null(object(vec![
                ("description", text()),
                ("body", text()),
                (
                    "files",
                    list(object(vec![("path", text()), ("content", text())])),
                ),
            ])),
        ),
    ])
}

/// `z.string().min(1).max(100)`.
fn agent_id(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        Some(Value::String(given)) => {
            let length = given.encode_utf16().count();
            if length < 1 {
                issues.push("Too small: expected string to have >=1 characters".into());
                return None;
            }
            if length > 100 {
                issues.push("Too big: expected string to have <=100 characters".into());
                return None;
            }
            value.cloned()
        }
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `record:sendMessage`'s request.
pub fn send_message() -> Shape {
    object(vec![
        ("deviceId", Shape::Filled),
        ("message", message_send()),
    ])
}

/// `MessageSendSchema` (`packages/core/src/messages.ts`).
fn message_send() -> Shape {
    object(vec![
        ("recipientId", Shape::Filled),
        ("projectId", optional(nullable(text()))),
        ("jobId", optional(nullable(text()))),
        ("source", Shape::Filled),
        ("body", Shape::Filled),
        ("options", Shape::Custom(sent_options)),
        ("subject", optional(nullable(Shape::Filled))),
    ])
}

/// `RecordAttachmentSchema`.
fn file() -> Shape {
    object(vec![
        ("id", text()),
        ("name", text()),
        ("mimeType", text()),
        ("size", count()),
    ])
}

fn mention() -> Shape {
    Shape::Both(
        Box::new(Shape::Kinds(
            "type",
            vec![
                (
                    "human",
                    object(vec![
                        ("type", Shape::Literal("human")),
                        ("personId", or_null(text())),
                    ]),
                ),
                (
                    "agent",
                    object(vec![("type", Shape::Literal("agent")), ("agentId", text())]),
                ),
            ],
        )),
        Box::new(object(vec![
            ("status", or(text(), || json!("open"))),
            ("addressedBy", or_null(text())),
        ])),
    )
}

const PURPOSES: &[&str] = &[
    "memory_select",
    "memory_extract",
    "memory_consolidate",
    "learning_review",
    "prompt_suggestion",
];

const FAILURES: &[&str] = &[
    "timeout",
    "schema",
    "budget",
    "quota",
    "signed_out",
    "sign_in_unreachable",
    "error",
];

/// `RecordRunCommandSchema`'s keys after `kind` and `id`.
fn run_keys() -> Vec<(&'static str, Shape)> {
    let number = || Shape::Number(Least::Any);
    vec![
        ("runId", text()),
        ("itemId", text()),
        ("agentId", or_null(text())),
        ("stepId", or_null(text())),
        ("action", text()),
        ("status", text()),
        ("startedAt", or_null(number())),
        ("endedAt", or_null(number())),
        ("error", or_null(text())),
        ("result", or_null(Shape::Unknown)),
        ("checks", or_null(Shape::Unknown)),
        ("verification", or_null(Shape::Unknown)),
        ("tokensIn", or_null(number())),
        ("tokensOut", or_null(number())),
        ("cacheReadTokens", or_null(number())),
        ("cacheWriteTokens", or_null(number())),
        ("turns", or_null(number())),
        ("turnsScope", or_null(text())),
        ("costCents", or_null(number())),
        (
            "attempt",
            or(Shape::Int(Least::AboveZero, None), || json!(1)),
        ),
        ("initiationId", or_null(text())),
        (
            "interruption",
            or_null(Shape::OneOf(&["quit", "restart", "sleep", "limit"])),
        ),
        ("dryRun", or(Shape::Flag, || json!(false))),
        ("updatedAt", or(number(), || json!(0))),
    ]
}

/// `RecordRunCommandSchema` on its own, as `record:createItem` carries the run it reports.
pub fn run_command() -> Shape {
    let mut keys = vec![("kind", Shape::Literal("run")), ("id", text())];
    keys.append(&mut run_keys());
    object(keys)
}

/// `RecordCommandSchema`: each member under its `kind`, in the union's order.
fn command() -> Shape {
    let member = |kind: &'static str, mut keys: Vec<(&'static str, Shape)>| {
        let mut all = vec![("kind", Shape::Literal(kind)), ("id", text())];
        all.append(&mut keys);
        (kind, object(all))
    };
    let number = || Shape::Number(Least::Any);
    Shape::Kinds(
        "kind",
        vec![
            member(
                "pin",
                vec![
                    ("itemId", text()),
                    ("commentId", text()),
                    ("pinned", Shape::Flag),
                ],
            ),
            member(
                "mention",
                vec![
                    ("itemId", text()),
                    ("commentId", text()),
                    ("targetType", Shape::OneOf(&["human", "agent"])),
                    ("targetId", nullable(text())),
                    ("status", text()),
                    ("addressedBy", nullable(text())),
                ],
            ),
            member(
                "attachment",
                vec![
                    ("itemId", text()),
                    ("commentId", or_null(text())),
                    ("attachmentId", text()),
                    ("name", text()),
                    ("mimeType", text()),
                    ("size", count()),
                    ("dataBase64", or(text(), || json!(""))),
                ],
            ),
            member(
                "attachmentRemoval",
                vec![
                    ("itemId", text()),
                    ("attachmentId", text()),
                    ("name", or(text(), || json!(""))),
                    ("mimeType", or(text(), || json!(""))),
                ],
            ),
            member(
                "transition",
                vec![
                    ("transitionId", text()),
                    ("itemId", text()),
                    ("fromStepId", or_null(text())),
                    ("toStepId", text()),
                    ("toPipelineId", or_null(text())),
                    ("actor", text()),
                    ("runId", or_null(text())),
                    ("reason", or_null(text())),
                    ("resultKey", optional(nullable(text()))),
                ],
            ),
            member(
                "comment",
                vec![
                    ("itemId", text()),
                    ("commentId", text()),
                    (
                        "authorType",
                        Shape::OneOf(&["human", "agent", "engine", "module"]),
                    ),
                    ("authorId", or_null(text())),
                    ("runId", or_null(text())),
                    ("parentId", or_null(text())),
                    ("body", text()),
                    ("kindOfComment", or(text(), || json!("note"))),
                    ("options", Shape::Custom(stored_options)),
                    ("mentions", or(list(mention()), || json!([]))),
                    ("pinned", or(Shape::Flag, || json!(false))),
                    ("attachments", or(list(file()), || json!([]))),
                    ("createdAt", number()),
                ],
            ),
            member("run", run_keys()),
            member(
                "runEvents",
                vec![
                    ("runId", text()),
                    ("itemId", text()),
                    (
                        "events",
                        Shape::List(
                            Box::new(object(vec![
                                ("seq", count()),
                                ("ts", number()),
                                ("type", text()),
                                ("payload", Shape::Present),
                            ])),
                            Some(1000),
                        ),
                    ),
                ],
            ),
            member("claim", vec![("itemId", text()), ("commentId", text())]),
            member(
                "assign",
                vec![
                    ("itemId", text()),
                    ("personId", text()),
                    ("commentId", text()),
                ],
            ),
            member(
                "takeover",
                vec![
                    ("itemId", text()),
                    ("commentId", text()),
                    ("fromPersonId", text()),
                ],
            ),
            (
                "watch",
                object(vec![
                    ("itemId", text()),
                    ("stepId", text()),
                    ("initiationId", nullable(text())),
                    ("startedAt", number()),
                    ("lastCheckedAt", nullable(number())),
                    ("nextCheckAt", number()),
                    ("checks", count()),
                    ("consecutiveFailures", count()),
                    ("lastError", nullable(text())),
                    ("postedNewsIds", Shape::List(Box::new(text()), Some(10_000))),
                    ("updatedAt", or(number(), || json!(0))),
                    ("kind", Shape::Literal("watch")),
                    ("id", text()),
                ]),
            ),
            member(
                "sideCall",
                vec![
                    ("itemId", text()),
                    ("sideCallId", text()),
                    ("purpose", Shape::OneOf(PURPOSES)),
                    ("runId", nullable(text())),
                    ("backend", text()),
                    ("model", nullable(text())),
                    ("tokensIn", count()),
                    ("tokensOut", count()),
                    ("costMicrocents", count()),
                    ("startedAt", number()),
                    ("durationMs", Shape::Number(Least::Zero)),
                    ("outcome", Shape::OneOf(&["succeeded", "failed"])),
                    ("reason", nullable(Shape::OneOf(FAILURES))),
                    ("cacheReadTokens", optional(nullable(count()))),
                    ("cacheWriteTokens", optional(nullable(count()))),
                    (
                        "forkMode",
                        optional(nullable(Shape::OneOf(&["sample", "prediction", "plain"]))),
                    ),
                    ("forkFallbackReason", optional(nullable(text()))),
                ],
            ),
            member(
                "rebind",
                vec![
                    ("itemId", text()),
                    ("version", Shape::Int(Least::AboveZero, None)),
                    ("commentId", text()),
                    ("note", or(text(), || json!(""))),
                ],
            ),
            member(
                "sendMessage",
                vec![
                    ("itemId", text()),
                    ("messageId", text()),
                    ("message", message_send()),
                ],
            ),
        ],
    )
}
