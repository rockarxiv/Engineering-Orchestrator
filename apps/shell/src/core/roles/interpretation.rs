//! The system agent's reading of a free-text reply to a parked builtin or module step (EO-184,
//! `roles/interpretation.ts`).
//!
//! A step that asked with options can match a reply that names one; a reply that names none is
//! handed to the system agent once, and what it read is filed under the reply as a `decision`
//! (which [`answers`](super::answers) then treats as the answer), or as a note saying what it did
//! instead, or as an escalation saying the reply could not be used. Nothing here moves the item.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, Thrown, comments, runs};

use super::answers::newest_answer_to_last_ask;
use super::outputs::{Interpreted, interpreted};
use super::reads::{list_agents, step_for_item};
use super::{SYSTEM_ROLE, agent_author, field, same, template, text};
use crate::core::trials::on_behalf::{is_stand_in_reply, stand_in_agent_ids};

/// `INTERPRET_ACTION`.
// recorded-literal: the constant INTERPRET_ACTION from @eo/core
pub const INTERPRET_ACTION: &str = "interpret";

/// `systemAgent(db)`: the first dispatchable agent holding the system role.
fn system_agent(store: &Store) -> Outcome<Option<Value>> {
    Ok(list_agents(store)?.into_iter().find(|agent| {
        text(agent, "role") == Some(SYSTEM_ROLE)
            && field(agent, "enabled") == Some(&Value::Bool(true))
            && field(agent, "archivedAt") == Some(&Value::Null)
    }))
}

/// `interpretationOf(db, itemId, commentId)`: the interpret run already started on this reply.
fn interpretation_of(store: &Store, item_id: &str, comment_id: &Value) -> Outcome<Option<Value>> {
    Ok(runs::list_runs_for_item(store, item_id)?
        .into_iter()
        .find(|run| {
            text(run, "action") == Some(INTERPRET_ACTION)
                && same(field(run, "initiationId"), Some(comment_id))
        }))
}

/// `parsedResultOf(result)`: what an answer holds under `parsed`, else the whole of it. `in` on a
/// value that is not an object throws, as the TypeScript's does.
fn parsed_result_of(result: &Value) -> Outcome<Value> {
    match result {
        Value::Null => Ok(Value::Null),
        Value::Object(object) => Ok(object
            .get("parsed")
            .cloned()
            .unwrap_or_else(|| result.clone())),
        Value::Array(_) => Ok(result.clone()),
        other => Err(Thrown(format!(
            "Cannot use 'in' operator to search for 'parsed' in {}",
            template(Some(other))
        ))),
    }
}

/// `outcomeOf(run)`: what a succeeded interpret run read, where its answer passes its schema.
fn outcome_of(run: &Value) -> Outcome<Option<Interpreted>> {
    let result = field(run, "result").unwrap_or(&Value::Null);
    if text(run, "status") != Some("succeeded") || result.is_null() {
        return Ok(None);
    }
    Ok(interpreted(&parsed_result_of(result)?))
}

/// `pendingInterpretation(db, item, parkedRun, enabled)`: the reply the system agent should read
/// for a step parked on a question, and the agent to read it — `{ commentId, agentId }` — or
/// `None`: when off, when the parked run was an agent's, when the step is not a builtin or module
/// step whose action the parked run ran, when the newest answer matched an option or was not a
/// person's, when that reply has been handed over already, or when no system agent can be
/// dispatched.
pub fn pending_interpretation(
    store: &Store,
    item: &Value,
    parked_run: &Value,
    enabled: bool,
) -> Outcome<Option<Value>> {
    if !enabled {
        return Ok(None);
    }
    if !same(field(parked_run, "agentId"), Some(&Value::Null)) {
        return Ok(None);
    }
    let Some(step) = step_for_item(store, item)? else {
        return Ok(None);
    };
    if !matches!(text(&step, "type"), Some("builtin" | "module")) {
        return Ok(None);
    }
    if !same(field(&step, "entryAction"), field(parked_run, "action")) {
        return Ok(None);
    }
    let item_id = text(item, "id").unwrap_or_default();
    let Some(newest) = newest_answer_to_last_ask(store, item_id)? else {
        return Ok(None);
    };
    if !newest["matched"].is_null() {
        return Ok(None);
    }
    let comment = &newest["comment"];
    if text(comment, "authorType") != Some("human") {
        return Ok(None);
    }
    let comment_id = field(comment, "id").cloned().unwrap_or(Value::Null);
    if interpretation_of(store, item_id, &comment_id)?.is_some() {
        return Ok(None);
    }
    Ok(system_agent(store)?.map(|agent| {
        json!({ "commentId": comment_id, "agentId": field(&agent, "id").cloned().unwrap_or(Value::Null) })
    }))
}

/// `InterpretationsOnItem`: the replies already handed to the system agent, the interpret runs
/// whose reading resumes the step, and the stand-ins whose replies count as the person's — each a
/// set, kept in the order first added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterpretationsOn {
    pub read: Vec<String>,
    pub resuming: Vec<String>,
    /// `None` where the caller built the state without them (`standIns?`).
    pub stand_ins: Option<Vec<String>>,
}

impl InterpretationsOn {
    /// As the recording writes the sets: arrays, in the order each was added to.
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "read": self.read, "resuming": self.resuming });
        if let (Some(stand_ins), Some(object)) = (&self.stand_ins, out.as_object_mut()) {
            object.insert("standIns".into(), json!(stand_ins));
        }
        out
    }

    /// The same read back.
    pub fn from_json(value: &Value) -> Self {
        let list = |key: &str| -> Vec<String> {
            field(value, key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            read: list("read"),
            resuming: list("resuming"),
            stand_ins: field(value, "standIns").map(|_| list("standIns")),
        }
    }
}

fn add(set: &mut Vec<String>, value: String) {
    if !set.contains(&value) {
        set.push(value);
    }
}

/// `interpretationsOn(db, itemId)`: every interpret run's reading on the item, gathered once for
/// the reads of a whole thread.
pub fn interpretations_on(store: &Store, item_id: &str) -> Outcome<InterpretationsOn> {
    let mut state = InterpretationsOn::default();
    for run in runs::list_runs_for_item(store, item_id)? {
        if text(&run, "action") != Some(INTERPRET_ACTION) {
            continue;
        }
        let Some(outcome) = outcome_of(&run)? else {
            continue;
        };
        if let Some(initiation) = field(&run, "initiationId").filter(|value| !value.is_null()) {
            add(&mut state.read, template(Some(initiation)));
        }
        if outcome.resumes_the_step() {
            add(&mut state.resuming, template(field(&run, "id")));
        }
    }
    state.stand_ins = Some(stand_in_agent_ids(store, item_id)?);
    Ok(state)
}

/// `awaitsTheStep(comment, state, pending)`: whether this comment is something the parked step
/// should wake for — a person's (or a stand-in's) reply nobody has read yet and that is not the
/// one about to be read, or a comment of an interpret run whose reading resumes it.
pub fn awaits_the_step(
    comment: &Value,
    state: &InterpretationsOn,
    pending: Option<&Value>,
) -> bool {
    if text(comment, "kind") == Some("output") {
        return false;
    }
    let stand_ins = state.stand_ins.as_deref().unwrap_or(&[]);
    if text(comment, "authorType") == Some("human") || is_stand_in_reply(comment, stand_ins) {
        let pending_comment = pending.and_then(|pending| field(pending, "commentId"));
        let id = field(comment, "id");
        return !same(id, pending_comment)
            && !id
                .and_then(Value::as_str)
                .is_some_and(|id| state.read.iter().any(|read| read == id));
    }
    text(comment, "runId").is_some_and(|run| state.resuming.iter().any(|id| id == run))
}

/// `replyBeingRead(db, itemId, runId)`: the reply the interpret run was started on, where it is a
/// person's on this item, else the newest answer where a person wrote it.
fn reply_being_read(store: &Store, item_id: &str, run_id: &str) -> Outcome<Value> {
    let initiation = runs::get_run(store, run_id)?
        .and_then(|run| field(&run, "initiationId").cloned())
        .filter(|initiation| !initiation.is_null());
    let named = match initiation {
        None => None,
        Some(initiation) => comments::get_comment(store, &template(Some(&initiation)))?,
    };
    if let Some(named) = named
        && text(&named, "itemId") == Some(item_id)
        && text(&named, "authorType") == Some("human")
    {
        return Ok(field(&named, "id").cloned().unwrap_or(Value::Null));
    }
    let newest = newest_answer_to_last_ask(store, item_id)?;
    Ok(match newest {
        Some(newest) if text(&newest["comment"], "authorType") == Some("human") => {
            newest["comment"]["id"].clone()
        }
        _ => Value::Null,
    })
}

/// `stepName(db, item)`: the step's name, or "this step".
fn step_name(store: &Store, item: &Value) -> Outcome<String> {
    Ok(
        match step_for_item(store, item)?
            .and_then(|step| field(&step, "name").cloned())
            .filter(|name| !name.is_null())
        {
            Some(name) => template(Some(&name)),
            None => "this step".to_owned(),
        },
    )
}

/// `postInterpretation(db, item, agentId, runId, parsedResult)`: what the system agent made of the
/// reply, left in the thread with nobody summoned by its prose; an unreadable answer still leaves
/// an escalation saying nothing was done with the reply (invariant 8).
pub fn post_interpretation(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let item_id = field(item, "id").cloned().unwrap_or(Value::Null);
    let post = |fields: Value| -> Outcome<Value> {
        let mut comment = json!({
            "itemId": item_id,
            "runId": run_id,
            "author": agent_author(agent_id),
        });
        if let (Some(comment), Value::Object(fields)) = (comment.as_object_mut(), fields) {
            comment.extend(fields);
        }
        comments::post_comment(store, &comment)
    };
    let Some(outcome) = interpreted(parsed_result) else {
        post(json!({
            "kind": "escalation",
            "body": "I read your reply but could not put my reading of it in a usable shape, so nothing has been done with it. Answer again, or use one of the options above.",
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
        }))?;
        return Ok(());
    };
    match outcome {
        Interpreted::Answered { answer, note } => {
            let parent = reply_being_read(store, &template(Some(&item_id)), run_id)?;
            let decision = post(json!({
                "parentId": parent,
                "kind": "decision",
                "body": answer,
                "parseBodyMentions": false,
            }))?;
            if let Some(note) = note.filter(|note| !crate::ported::js_trim(note).is_empty()) {
                post(json!({
                    "parentId": field(&decision, "id").cloned().unwrap_or(Value::Null),
                    "kind": "note",
                    "body": note,
                    "parseBodyMentions": false,
                }))?;
            }
        }
        Interpreted::Acted { summary, retry } => {
            let name = step_name(store, item)?;
            let body = if retry {
                format!("{summary}\n\nRunning \"{name}\" again.")
            } else {
                format!("{summary}\n\nNot running \"{name}\" again — reply if you want it retried.")
            };
            post(json!({ "kind": "note", "body": body, "parseBodyMentions": false }))?;
        }
        Interpreted::Unusable { problem } => {
            post(json!({
                "kind": "escalation",
                "body": format!("I could not use your reply for this: {problem}"),
                "mentions": [{ "type": "human" }],
                "parseBodyMentions": false,
            }))?;
        }
    }
    Ok(())
}
