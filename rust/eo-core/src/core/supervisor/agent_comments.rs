//! `supervisor/agentComments.ts`: the comment an agent asked for with the `comment` tool (EO-543),
//! posted as the call is made, with the answer the tool gives the agent.
//!
//! A call that is not the shape the tool advertises (`CommentToolArgsSchema`, read here as zod 4
//! reads it), or that mentions somebody EO cannot find, is refused while the agent can still fix
//! it. A blocking comment is posted as an `escalation` (an `output` for the agent whose
//! deliverable it is, EO-298) and the turn ends with the run parked for a reply (invariant 9);
//! past the mention-depth cap an agent-to-agent escalation goes to the person and says so
//! (invariant 8). Every write is the store's.

use serde_json::{Map, Value, json};

use super::escalation::{MENTION_DEPTH_CAP, compute_mention_depth, resolve_and_validate_mentions};
use crate::core::memory::js::items;
use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;
use crate::ported::{expected, received};

const KINDS: [&str; 5] = ["note", "question", "decision", "approval", "output"];

/// `CommentToolArgsSchema.safeParse(args)`: the call as the schema reads it, or zod's issues.
pub fn comment_tool_args(args: &Value) -> Result<Value, Vec<String>> {
    let Value::Object(fields) = args else {
        return Err(vec![format!(
            "Invalid input: expected object, received {}",
            received(Some(args))
        )]);
    };
    let mut issues = Vec::new();
    let mut out = Map::new();
    match fields.get("body") {
        Some(Value::String(body)) => {
            out.insert("body".into(), json!(body));
        }
        other => issues.push(expected("string", other)),
    }
    let strings = |key: &str, value: &Value, issues: &mut Vec<String>| -> Option<Value> {
        let Value::Array(entries) = value else {
            issues.push(expected("array", Some(value)));
            return None;
        };
        let before = issues.len();
        for entry in entries {
            if !entry.is_string() {
                issues.push(expected("string", Some(entry)));
            }
        }
        let _ = key;
        (issues.len() == before).then(|| value.clone())
    };
    match fields.get("mentions") {
        None => {
            out.insert("mentions".into(), json!([]));
        }
        Some(value) => {
            if let Some(mentions) = strings("mentions", value, &mut issues) {
                out.insert("mentions".into(), mentions);
            }
        }
    }
    match fields.get("kind") {
        None => {
            out.insert("kind".into(), json!("note"));
        }
        Some(Value::String(kind)) if KINDS.contains(&kind.as_str()) => {
            out.insert("kind".into(), json!(kind));
        }
        Some(_) => issues.push(format!(
            "Invalid option: expected one of {}",
            KINDS
                .iter()
                .map(|kind| format!("\"{kind}\""))
                .collect::<Vec<_>>()
                .join("|")
        )),
    }
    if let Some(value) = fields.get("options")
        && let Some(options) = strings("options", value, &mut issues)
    {
        out.insert("options".into(), options);
    }
    match fields.get("blocking") {
        None => {
            out.insert("blocking".into(), json!(false));
        }
        Some(Value::Bool(blocking)) => {
            out.insert("blocking".into(), json!(blocking));
        }
        other => issues.push(expected("boolean", other)),
    }
    if issues.is_empty() {
        Ok(Value::Object(out))
    } else {
        Err(issues)
    }
}

fn refused(code: &str, problem: String) -> Value {
    json!({ "ends": false, "answer": { "ok": false, "code": code, "problem": problem } })
}

/// `writeAgentComment(db, turn, args)`: `{ answer, ends }` — what the tool answers the agent, and
/// whether the turn now ends awaiting the people it mentioned.
pub fn write_agent_comment(deps: Deps<'_>, turn: &Value, args: &Value) -> Outcome<Value> {
    let parsed = match comment_tool_args(args) {
        Ok(parsed) => parsed,
        Err(issues) => {
            return Ok(refused(
                "INVALID_ARGUMENT",
                format!("The comment was not posted: {}.", issues.join("; ")),
            ));
        }
    };
    let resolution = resolve_and_validate_mentions(deps, items(parsed.get("mentions")))?;
    if resolution["ok"] != json!(true) {
        return Ok(refused(
            "MENTION_REFUSED",
            format!(
                "The comment was not posted. {}",
                resolution["error"].as_str().unwrap_or_default()
            ),
        ));
    }
    let item_id = turn["itemId"].clone();
    let run_id = turn["runId"].clone();
    let author = json!({ "type": "agent", "agentId": turn["agentId"] });
    let is_output = parsed["kind"] == "output";
    let body = parsed["body"].as_str().unwrap_or_default().to_owned();

    if parsed["blocking"] == json!(true) {
        let mut targets = items(resolution.get("targets")).to_vec();
        let mut body = body;
        let mut redirected = false;
        if targets.iter().any(|target| target["type"] == "agent")
            && compute_mention_depth(deps, item_id.as_str().unwrap_or_default())?
                >= MENTION_DEPTH_CAP
        {
            targets = vec![json!({ "type": "human" })];
            redirected = true;
            if !is_output {
                body = format!(
                    "{body}\n\n(Escalation redirected to you: mention-depth cap of {MENTION_DEPTH_CAP} reached on this ticket.)"
                );
            }
        }
        let written = json!({
            "itemId": item_id,
            "runId": run_id,
            "author": author,
            "body": body,
            "mentions": targets,
            "endsRun": true,
        });
        let comment = if is_output {
            comments::post_output_comment(deps.store, &written)?
        } else {
            let mut escalation = written;
            escalation["kind"] = json!("escalation");
            comments::post_comment(deps.store, &escalation)?
        };
        if redirected && is_output {
            comments::post_comment(
                deps.store,
                &json!({
                    "itemId": item_id,
                    "author": { "type": "engine" },
                    "kind": "note",
                    "body": format!("Escalation redirected to you: mention-depth cap of {MENTION_DEPTH_CAP} reached on this ticket."),
                }),
            )?;
        }
        let text = if redirected {
            format!(
                "Comment posted. The mention-depth cap of {MENTION_DEPTH_CAP} is reached on this ticket, so it went to the person instead of the agent you named. "
            )
        } else {
            "Comment posted and the people you mentioned have been notified. ".to_owned()
        } + "Your run ends here; it will resume when someone replies. Stop working now.";
        return Ok(json!({
            "ends": true,
            "answer": {
                "ok": true,
                "text": text,
                "data": { "commentId": comment["id"], "blocking": true, "redirectedToPerson": redirected },
            },
        }));
    }

    let written = json!({
        "itemId": item_id,
        "runId": run_id,
        "author": author,
        "body": body,
        "mentions": resolution["targets"],
        "options": parsed.get("options").cloned().unwrap_or(Value::Null),
        "parseBodyMentions": false,
    });
    let comment = if is_output {
        comments::post_output_comment(deps.store, &written)?
    } else {
        let mut said = written;
        said["kind"] = parsed["kind"].clone();
        comments::post_comment(deps.store, &said)?
    };
    Ok(json!({
        "ends": false,
        "answer": {
            "ok": true,
            "text": "Comment posted. Continue with your work.",
            "data": { "commentId": comment["id"], "blocking": false },
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_s_arguments_are_read_as_zod_reads_them() {
        assert_eq!(
            comment_tool_args(&json!({ "body": "Hi" })),
            Ok(json!({ "body": "Hi", "mentions": [], "kind": "note", "blocking": false }))
        );
        assert_eq!(
            comment_tool_args(&json!({ "mentions": [1], "kind": "rejection", "blocking": "yes" })),
            Err(vec![
                "Invalid input: expected string, received undefined".to_owned(),
                "Invalid input: expected string, received number".to_owned(),
                "Invalid option: expected one of \"note\"|\"question\"|\"decision\"|\"approval\"|\"output\"".to_owned(),
                "Invalid input: expected boolean, received string".to_owned(),
            ])
        );
    }
}
