//! What a role's run leaves in the thread once it has ended, for the roles whose whole record is
//! one comment, and the questions an agent asked (KAN-29): `handoff.ts`, `clarification.ts`,
//! `mentionReply.ts` and `clarificationQuestions.ts`.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, Thrown, comments};

use super::outputs::{clarify_understanding, implement_handoff, respond_message};
use super::{agent_author, field, template, text};
use crate::core::trials::on_behalf::{is_stand_in_reply, stand_in_agent_ids};

/// `item.id`, as the posters hand it to `postComment`.
fn item_id(item: &Value) -> Value {
    field(item, "id").cloned().unwrap_or(Value::Null)
}

/// `postImplementHandoff(db, item, agentId, runId, parsedResult)` (KAN-31): the implementer's
/// account of its own work, a note mentioning nobody. Nothing where the answer fails its schema
/// (A-02 already validated it).
pub fn post_implement_handoff(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let Some(handoff) = implement_handoff(parsed_result) else {
        return Ok(());
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id(item),
            "runId": run_id,
            "author": agent_author(agent_id),
            "kind": "note",
            "body": handoff,
        }),
    )?;
    Ok(())
}

/// `postClarificationNote(db, item, agentId, runId, parsedResult)` (KAN-19): that work which
/// arrived already written can be implemented as it stands, with what it was understood to be.
pub fn post_clarification_note(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let Some(understanding) = clarify_understanding(parsed_result) else {
        return Ok(());
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id(item),
            "runId": run_id,
            "author": agent_author(agent_id),
            "kind": "note",
            "body": format!("Ready to implement, as written.\n\n{understanding}"),
        }),
    )?;
    Ok(())
}

/// `postMentionReply(db, item, agentId, runId, parsedResult)`: the answer to whoever
/// `@`-mentioned the agent, posted as the agent so that it closes the mention, and posted even
/// when unreadable (invariant 8: an unposted answer leaves the mention open and dispatches again).
pub fn post_mention_reply(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let body = respond_message(parsed_result).unwrap_or_else(|| {
        "This agent finished without a readable reply. Its full result is on the run.".to_owned()
    });
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id(item),
            "runId": run_id,
            "author": agent_author(agent_id),
            "kind": "note",
            "body": body,
            "parseBodyMentions": false,
        }),
    )?;
    Ok(())
}

/// `postClarificationQuestions(db, item, agentId, runId, asked)` (KAN-29): one question comment per
/// question, each mentioning the person, its `why` on a line of its own and its options offered.
pub fn post_clarification_questions(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    asked: &Value,
) -> Outcome<()> {
    let questions = match field(asked, "questions") {
        Some(Value::Array(questions)) => questions.clone(),
        _ => {
            return Err(Thrown("asked.questions is not iterable".to_owned()));
        }
    };
    for question in &questions {
        let options = match field(question, "options") {
            Some(Value::Array(options)) if !options.is_empty() => Value::Array(options.clone()),
            Some(Value::Array(_)) => Value::Null,
            _ => {
                return Err(Thrown(
                    "Cannot read properties of undefined (reading 'length')".to_owned(),
                ));
            }
        };
        comments::post_comment(
            store,
            &json!({
                "itemId": item_id(item),
                "runId": run_id,
                "author": agent_author(agent_id),
                "kind": "question",
                "mentions": [{ "type": "human" }],
                "body": format!(
                    "{}\n\n_{}_",
                    template(field(question, "question")),
                    template(field(question, "why"))
                ),
                "options": options,
            }),
        )?;
    }
    Ok(())
}

/// `unansweredQuestions(db, itemId)`: the agent's questions on the item nobody has replied under
/// yet, a stand-in's reply on a trial item answering as the person's would (EO-585).
pub fn unanswered_questions(store: &Store, item_id: &str) -> Outcome<Vec<Value>> {
    let thread = comments::list_comments_for_item(store, item_id)?;
    let stand_ins = stand_in_agent_ids(store, item_id)?;
    let answered: Vec<&Value> = thread
        .iter()
        .filter(|comment| {
            field(comment, "parentId").is_some_and(crate::ported::js::truthy)
                && (text(comment, "authorType") == Some("human")
                    || is_stand_in_reply(comment, &stand_ins))
        })
        .filter_map(|comment| field(comment, "parentId"))
        .collect();
    Ok(thread
        .iter()
        .filter(|comment| {
            text(comment, "kind") == Some("question")
                && text(comment, "authorType") == Some("agent")
                && !answered.contains(&field(comment, "id").unwrap_or(&Value::Null))
        })
        .map(|comment| field(comment, "id").cloned().unwrap_or(Value::Null))
        .collect())
}
