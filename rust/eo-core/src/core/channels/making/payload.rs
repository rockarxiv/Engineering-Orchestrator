//! The contract's payloads for filing work (`packages/core/src/ipc.ts`'s `work:submitItem` and
//! `work:submitPlan`, `ipc-schemas.ts`'s `JiraIssueKeySchema`, `schemas/refine.ts`'s
//! `RefineStorySchema`), as zod reads them: [`Node`] trees mirroring each schema field by field,
//! read by R4's zod reader, so a payload is refused in zod 4's words and order and a parsed one
//! carries zod's defaults (`acceptanceCriteria`, `touches`, `dependsOn`, the four repro fields).

use serde_json::{Value, json};

use crate::core::channels::pipelines::payload::{
    array, defaulted, literal, non_empty, nullable, object, one_of, optional, string,
};
use crate::core::output_schemas::zod::{Check, Node, NumberCheck, Unread, parse_payload};

/// `MAX_COMMENT_ATTACHMENTS`: how many files one call may name by path.
const MAX_PATHS: f64 = 8.0;

fn boolean() -> Node {
    Node::Boolean
}

/// `ItemPrioritySchema`: `z.number().int().min(0)`.
fn priority() -> Node {
    Node::Number(vec![NumberCheck::Int, NumberCheck::Gte(0.0)])
}

/// `z.number().int().nonnegative()`.
fn index() -> Node {
    Node::Number(vec![NumberCheck::Int, NumberCheck::Gte(0.0)])
}

/// `DependencyWaitSchema`.
fn wait() -> Node {
    one_of(&["finished", "reached", "none"])
}

/// `DependencyGateOnItemSchema`: `{ item, wait, step? }`.
pub(crate) fn dependency_gate_on_item() -> Node {
    object(vec![
        ("item", non_empty()),
        ("wait", wait()),
        ("step", optional(non_empty())),
    ])
}

/// `DependencyOnItemSchema`: a key, or `{ item, wait, step? }`.
pub(crate) fn dependency_on_item() -> Node {
    Node::AnyOf(vec![non_empty(), dependency_gate_on_item()])
}

/// `ModuleCreationSchema` (`schemas/modules.ts`): what `ctx.createItem()` asked for, as a device
/// sends it to the record (`record:createItem`, W8 LB-1).
pub(crate) fn module_creation() -> Node {
    object(vec![
        ("idempotencyKey", non_empty()),
        ("type", non_empty()),
        ("title", non_empty()),
        ("body", string()),
        ("spec", Node::Record(Box::new(Node::Unknown))),
        ("pipeline", optional(non_empty())),
        ("parent", optional(non_empty())),
        ("repository", optional(non_empty())),
        ("existingBranch", optional(non_empty())),
        (
            "wait",
            optional(one_of(&["none", "this_waits", "created_waits"])),
        ),
        ("dependsOn", optional(array(dependency_on_item()))),
    ])
}

/// A value read as `schema`: what zod parses it to, or `None` with zod's issues pushed. For a key
/// of a request whose other keys another reader checks.
pub(crate) fn read_as(
    schema: &Node,
    value: Option<&Value>,
    issues: &mut Vec<String>,
) -> Option<Value> {
    match parse_payload(schema, value) {
        Ok(Ok(parsed)) => Some(parsed),
        Ok(Err(found)) => {
            issues.extend(found);
            None
        }
        Err(Unread) => {
            issues.push("Invalid input".to_owned());
            None
        }
    }
}

/// `DependencyOnStorySchema`: a story's index, or `{ story, wait, step? }`.
fn dependency_on_story() -> Node {
    Node::AnyOf(vec![
        index(),
        object(vec![
            ("story", index()),
            ("wait", wait()),
            ("step", optional(non_empty())),
        ]),
    ])
}

/// `ItemPathsSchema`: `z.array(z.string().min(1)).max(8)`.
fn paths() -> Node {
    Node::Array(Box::new(non_empty()), vec![Check::Max(MAX_PATHS)])
}

/// `PathsFromSchema`.
fn paths_from() -> Node {
    Node::Union {
        discriminator: "kind".to_owned(),
        options: vec![
            object(vec![("kind", literal("anywhere"))]),
            object(vec![
                ("kind", literal("directory")),
                ("directory", nullable(string())),
            ]),
        ],
    }
}

/// `/^\S+$/`: one or more characters, none of them JavaScript's whitespace.
fn no_spaces(text: &str) -> bool {
    !text.is_empty()
        && !text
            .chars()
            .any(|c| crate::ported::js_trim(c.encode_utf8(&mut [0; 4])).is_empty())
}

/// `/^[A-Z][A-Z0-9_]+-\d+$/`.
fn jira_key_shape(text: &str) -> bool {
    let Some((project, number)) = text.rsplit_once('-') else {
        return false;
    };
    let mut letters = project.chars();
    letters.next().is_some_and(|c| c.is_ascii_uppercase())
        && project.chars().count() >= 2
        && letters.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// `JiraIssueKeySchema`: trimmed, upper-cased, then held to the shape of a key.
fn jira_issue_key() -> Node {
    Node::String(vec![
        Check::Trim,
        Check::ToUpperCase,
        Check::Pattern(jira_key_shape, "A Jira issue key looks like KAN-123."),
    ])
}

/// `touches`: `z.array(z.string().min(1).regex(/^\S+$/, …)).default([])`.
fn touches() -> Node {
    defaulted(
        array(Node::String(vec![
            Check::Min(1.0),
            Check::Pattern(
                no_spaces,
                "must be a repository-relative path, with no spaces",
            ),
        ])),
        json!([]),
    )
}

/// `z.record(z.string().min(1), z.unknown())`.
fn spec() -> Node {
    Node::Record(Box::new(Node::Unknown))
}

/// `ACTING_DEVICE`'s `actingDeviceId`: `z.string().max(100).nullable().optional()`.
fn acting_device() -> Node {
    optional(nullable(Node::String(vec![Check::Max(100.0)])))
}

/// `work:submitItem`'s payload.
fn submit_item() -> Node {
    object(vec![
        ("actingDeviceId", acting_device()),
        ("projectId", optional(nullable(string()))),
        ("pipeline", optional(string())),
        ("type", non_empty()),
        ("title", non_empty()),
        ("body", string()),
        ("parent", optional(string())),
        ("repository", optional(string())),
        (
            "acceptanceCriteria",
            defaulted(array(non_empty()), json!([])),
        ),
        ("priority", optional(priority())),
        ("reference", optional(string())),
        ("reviewers", optional(array(string()))),
        ("spec", optional(spec())),
        ("touches", defaulted(array(non_empty()), json!([]))),
        (
            "dependsOn",
            defaulted(array(dependency_on_item()), json!([])),
        ),
        ("paths", optional(paths())),
        ("pathsFrom", optional(paths_from())),
        ("jiraKey", optional(jira_issue_key())),
        ("jiraSync", optional(boolean())),
        ("stepsToReproduce", defaulted(string(), json!(""))),
        ("expected", defaulted(string(), json!(""))),
        ("actual", defaulted(string(), json!(""))),
        ("environment", defaulted(string(), json!(""))),
    ])
}

/// `RefineStorySchema.extend({ paths, spec })`: one story of a plan.
fn plan_story() -> Node {
    object(vec![
        ("title", non_empty()),
        ("repository", optional(string())),
        ("body", string()),
        (
            "acceptance_criteria",
            Node::Array(Box::new(non_empty()), vec![Check::Min(1.0)]),
        ),
        (
            "depends_on",
            defaulted(array(dependency_on_story()), json!([])),
        ),
        ("touches", touches()),
        ("jira_key", optional(string())),
        ("jira_sync", optional(boolean())),
        ("base_branch", optional(string())),
        ("existing_branch", optional(string())),
        ("priority", optional(priority())),
        ("paths", optional(paths())),
        ("spec", optional(spec())),
    ])
}

/// `work:submitPlan`'s payload.
fn submit_plan() -> Node {
    object(vec![
        ("projectId", optional(nullable(string()))),
        ("pipeline", optional(string())),
        ("title", non_empty()),
        ("understanding", non_empty()),
        (
            "decisions",
            defaulted(
                array(object(vec![
                    ("topic", non_empty()),
                    ("decision", non_empty()),
                ])),
                json!([]),
            ),
        ),
        ("priority", optional(priority())),
        ("reference", optional(string())),
        ("reviewers", optional(array(string()))),
        (
            "stories",
            Node::Array(Box::new(plan_story()), vec![Check::Min(1.0)]),
        ),
        ("paths", optional(paths())),
        ("pathsFrom", optional(paths_from())),
        ("jiraKey", optional(string())),
        ("jiraSync", optional(boolean())),
    ])
}

/// `channel`'s payload read as its schema, or `None` for a channel not read here.
pub fn parse(
    channel: &str,
    payload: Option<&Value>,
) -> Option<Result<Result<Value, Vec<String>>, Unread>> {
    let schema = match channel {
        "work:submitItem" => submit_item(),
        "work:submitPlan" => submit_plan(),
        _ => return None,
    };
    Some(parse_payload(&schema, payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jira_key_is_trimmed_upper_cased_and_held_to_its_shape() {
        assert!(jira_key_shape("KAN-123"));
        assert!(jira_key_shape("A_1-9"));
        assert!(!jira_key_shape("K-1"));
        assert!(!jira_key_shape("KAN-"));
        assert!(!jira_key_shape("1AN-2"));
        let parsed = parse_payload(&jira_issue_key(), Some(&json!("  kan-7 "))).expect("read");
        assert_eq!(parsed, Ok(json!("KAN-7")));
        let refused = parse_payload(&jira_issue_key(), Some(&json!("nope"))).expect("read");
        assert_eq!(
            refused,
            Err(vec!["A Jira issue key looks like KAN-123.".to_owned()])
        );
    }

    #[test]
    fn a_touched_path_has_no_spaces() {
        assert!(no_spaces("src/a.ts"));
        assert!(!no_spaces("src/a b.ts"));
        assert!(!no_spaces(""));
    }
}
