//! What a step that stopped and asked may treat as an answer (EO-183, `roles/answers.ts`).
//!
//! Comments are the only channel (invariant 4), so a parked step hears its answer by finding it
//! in the thread, and every reader agrees through this one: newest reply wins; only what a person
//! wrote here (not a comment pulled from Jira); only what came after EO's most recent
//! escalation; and, since EO-184, the system agent's reading of a reply filed under it, and since
//! EO-585 a stand-in's reply on a trial item.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, comments};

use super::reads::list_agents;
use super::{SYSTEM_ROLE, field, text, thrown};
use crate::core::trials::on_behalf::{
    is_stand_in_reply, stand_in_agent_ids, without_on_your_behalf_note,
};

/// `isReplyFromPerson(comment)`.
fn is_reply_from_person(comment: &Value) -> bool {
    text(comment, "authorType") == Some("human")
        && field(comment, "jiraCommentId") == Some(&Value::Null)
}

/// `systemAgentIds(db, thread)`: read only where the thread holds an agent's comment.
fn system_agent_ids(store: &Store, thread: &[Value]) -> Outcome<Vec<String>> {
    if !thread
        .iter()
        .any(|comment| text(comment, "authorType") == Some("agent"))
    {
        return Ok(Vec::new());
    }
    Ok(list_agents(store)?
        .iter()
        .filter(|agent| text(agent, "role") == Some(SYSTEM_ROLE))
        .filter_map(|agent| text(agent, "id").map(str::to_owned))
        .collect())
}

/// `lastAskIndex(thread)`: EO's last escalation, or `None` where it has asked nothing.
fn last_ask_index(thread: &[Value]) -> Option<usize> {
    thread.iter().rposition(|comment| {
        text(comment, "authorType") == Some("engine") && text(comment, "kind") == Some("escalation")
    })
}

/// `answersFrom(thread, start, systemAgents, standIns)`: the answers from `start` on, in thread
/// order.
fn answers_from(
    thread: &[Value],
    start: usize,
    system_agents: &[String],
    stand_ins: &[String],
) -> Vec<Value> {
    let mut parents: Vec<String> = Vec::new();
    let mut answers = Vec::new();
    for (position, comment) in thread.iter().enumerate() {
        let id = text(comment, "id").unwrap_or_default().to_owned();
        if position >= start && is_reply_from_person(comment) {
            parents.push(id);
            answers.push(comment.clone());
            continue;
        }
        if position >= start && is_stand_in_reply(comment, stand_ins) {
            parents.push(id);
            let mut words = comment.clone();
            if let Some(object) = words.as_object_mut() {
                let body = without_on_your_behalf_note(text(comment, "body").unwrap_or_default());
                object.insert("body".into(), Value::String(body));
            }
            answers.push(words);
            continue;
        }
        let from_system_agent = text(comment, "authorType") == Some("agent")
            && text(comment, "authorId")
                .is_some_and(|author| system_agents.iter().any(|id| id == author));
        if from_system_agent
            && text(comment, "parentId").is_some_and(|parent| parents.iter().any(|id| id == parent))
        {
            answers.push(comment.clone());
        }
    }
    answers
}

/// The thread, the position of EO's last ask in it, and the answers since.
type SinceLastAsk = (Vec<Value>, usize, Vec<Value>);

/// The thread, where EO last asked in it, and the answers since; `None` where EO asked nothing.
fn since_last_ask(store: &Store, item_id: &str) -> Outcome<Option<SinceLastAsk>> {
    let thread = comments::list_comments_for_item(store, item_id)?;
    let Some(last_ask) = last_ask_index(&thread) else {
        return Ok(None);
    };
    let system = system_agent_ids(store, &thread)?;
    let stand_ins = stand_in_agent_ids(store, item_id)?;
    let answers = answers_from(&thread, last_ask + 1, &system, &stand_ins);
    Ok(Some((thread, last_ask, answers)))
}

/// `answersSinceLastAsk(db, itemId)`: what a waiting step may read as an answer, empty where EO
/// has asked nothing.
pub fn answers_since_last_ask(store: &Store, item_id: &str) -> Outcome<Vec<Value>> {
    Ok(since_last_ask(store, item_id)?.map_or_else(Vec::new, |(_, _, answers)| answers))
}

/// `answersInThread(db, itemId)`: the same over the whole thread.
pub fn answers_in_thread(store: &Store, item_id: &str) -> Outcome<Vec<Value>> {
    let thread = comments::list_comments_for_item(store, item_id)?;
    let system = system_agent_ids(store, &thread)?;
    let stand_ins = stand_in_agent_ids(store, item_id)?;
    Ok(answers_from(&thread, 0, &system, &stand_ins))
}

/// `unwrapAnswer(text).toLowerCase()`.
fn said(words: &str) -> Outcome<String> {
    Ok(replies_rs::port::unwrap_answer(words.to_owned())
        .map_err(thrown)?
        .to_lowercase())
}

/// `newestAnswerToLastAsk(db, itemId)`: the newest answer since EO last asked, with what that ask
/// offered and which of its options the answer is — `{ comment, text, offered, matched }` — or
/// `None`.
pub fn newest_answer_to_last_ask(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    let Some((thread, last_ask, answers)) = since_last_ask(store, item_id)? else {
        return Ok(None);
    };
    let Some(newest) = answers.last() else {
        return Ok(None);
    };
    // `answerOptions(thread[lastAsk]?.options)`: the answers among them; an action button is
    // pressed, never said.
    let offered: Vec<Value> = match field(&thread[last_ask], "options") {
        Some(Value::Array(options)) => options
            .iter()
            .filter(|option| option.is_string())
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    let body = text(newest, "body").unwrap_or_default();
    let spoken = said(body)?;
    let mut matched = Value::Null;
    for option in &offered {
        if said(option.as_str().unwrap_or_default())? == spoken {
            matched = option.clone();
            break;
        }
    }
    Ok(Some(json!({
        "comment": newest,
        "text": field(newest, "body").cloned().unwrap_or(Value::Null),
        "offered": offered,
        "matched": matched,
    })))
}

/// `answerToLastAsk(db, itemId)`: the same without the comment.
pub fn answer_to_last_ask(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    Ok(newest_answer_to_last_ask(store, item_id)?.map(|newest| {
        json!({
            "text": newest["text"],
            "offered": newest["offered"],
            "matched": newest["matched"],
        })
    }))
}
