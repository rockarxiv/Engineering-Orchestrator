//! `supervisor/escalation.ts`: the mentions a comment may make, and how deep an agent-to-agent
//! chain runs (ARCHITECTURE.md, "Agent to agent").
//!
//! An unknown or archived agent named in a mention refuses the whole set, with the names that
//! would have worked (invariant 8). `computeMentionDepth` counts the agent-authored escalations
//! since the last person's comment, inside a running turn; `agentMentionChain` counts the hops
//! that are actually dispatched, at the door where dispatch happens (EO-212).

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::asked::{field, found, same};
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;

/// `MENTION_DEPTH_CAP`: consecutive agent-targeted escalations allowed since the last human
/// reply.
pub const MENTION_DEPTH_CAP: usize = 5;

/// `resolveAndValidateMentions(db, tokens)`: `{ ok: true, targets }`, or `{ ok: false, error }`
/// naming every token nobody answers to.
pub fn resolve_and_validate_mentions(deps: Deps<'_>, tokens: &[Value]) -> Outcome<Value> {
    if tokens.is_empty() {
        return Ok(json!({ "ok": true, "targets": [] }));
    }
    let listed = deps.ask("listAgents", Vec::new())?;
    let agents: Vec<&Value> = items(Some(&listed))
        .iter()
        .filter(|agent| matches!(get(agent, "archivedAt"), Some(Value::Null)))
        .collect();
    let mut targets = Vec::new();
    let mut unknown = Vec::new();
    for token in tokens {
        let said = eo_js::Js::of(token).to_js_string();
        let normalized =
            core_mentions_rs::port::normalize_mention_token(said.clone()).map_err(thrown)?;
        if normalized == "user" || normalized == "human" {
            targets.push(json!({ "type": "human" }));
            continue;
        }
        let mut matched = None;
        for agent in &agents {
            let matches = |key: &str| -> Outcome<bool> {
                let name = eo_js::Js::of(&field(agent, key)).to_js_string();
                core_mentions_rs::port::mention_matches(normalized.clone(), name).map_err(thrown)
            };
            if matches("role")? || matches("name")? {
                matched = Some(*agent);
                break;
            }
        }
        match matched {
            Some(agent) => targets.push(json!({ "type": "agent", "agentId": field(agent, "id") })),
            None => unknown.push(said),
        }
    }
    if !unknown.is_empty() {
        let mut valid = vec!["user".to_owned()];
        valid.extend(
            agents
                .iter()
                .map(|agent| eo_js::Js::of(&field(agent, "name")).to_js_string()),
        );
        let named: Vec<String> = unknown.iter().map(|token| format!("@{token}")).collect();
        return Ok(json!({
            "ok": false,
            "error": format!(
                "Unknown mention(s): {}. Valid mentions: {}.",
                named.join(", "),
                valid.join(", ")
            ),
        }));
    }
    Ok(json!({ "ok": true, "targets": targets }))
}

/// `computeMentionDepth(db, itemId)`: agent-authored escalations on the item since the last
/// person's comment (or since the beginning).
pub fn compute_mention_depth(deps: Deps<'_>, item_id: &str) -> Outcome<usize> {
    let depth: Option<i64> = deps.store.read(|connection| {
        connection
            .query_row(
                "select count(*) as depth from comments c where c.item_id = ?1 and c.kind = 'escalation' \
                 and c.author_type = 'agent' and c.created_at > coalesce((select max(created_at) from comments \
                 where item_id = ?1 and author_type = 'human'), 0)",
                [item_id],
                |row| row.get(0),
            )
            .optional()
    })?;
    Ok(usize::try_from(depth.unwrap_or(0)).unwrap_or(0))
}

/// `agentMentionChain(db, itemId, throughCommentId)`: `{ hops, agents }` — the agent-authored
/// comments naming another agent since the last person's comment, up to the one being weighed,
/// and every agent in them by name, in the order they first appear.
pub fn agent_mention_chain(
    deps: Deps<'_>,
    item_id: &str,
    through_comment_id: &str,
) -> Outcome<Value> {
    let listed = deps.ask("listCommentsForItem", vec![json!(item_id)])?;
    let thread = items(Some(&listed));
    let mut start = 0;
    for (index, comment) in thread.iter().enumerate() {
        if text(comment, "authorType") == Some("human") {
            start = index + 1;
        }
    }
    let end = thread
        .iter()
        .position(|comment| same(&field(comment, "id"), &json!(through_comment_id)))
        .map_or(thread.len() as isize - 1, |found| found as isize);
    let mut agents: Vec<String> = Vec::new();
    let mut hops = 0usize;
    let mut index = start as isize;
    while index <= end {
        let Some(comment) = usize::try_from(index).ok().and_then(|at| thread.get(at)) else {
            break;
        };
        index += 1;
        let author = field(comment, "authorId");
        if text(comment, "authorType") != Some("agent") || author.is_null() {
            continue;
        }
        let comment_id = eo_js::Js::of(&field(comment, "id")).to_js_string();
        let mentions = comments::list_mentions_for_comment(deps.store, &comment_id)?;
        let mut named = Vec::new();
        for mention in items(Some(&mentions)) {
            let target = field(mention, "targetId");
            if text(mention, "targetType") != Some("agent") || target.is_null() {
                continue;
            }
            if same(&target, &author) {
                continue;
            }
            named.push(target);
        }
        if named.is_empty() {
            continue;
        }
        hops += 1;
        for id in std::iter::once(author).chain(named) {
            let agent = found(deps.ask("getAgent", vec![id])?);
            let Some(name) = agent.as_ref().map(|agent| field(agent, "name")) else {
                continue;
            };
            if crate::core::unported::is_undefined(&name) {
                continue;
            }
            let name = eo_js::Js::of(&name).to_js_string();
            if !agents.contains(&name) {
                agents.push(name);
            }
        }
    }
    Ok(json!({ "hops": hops, "agents": agents }))
}
