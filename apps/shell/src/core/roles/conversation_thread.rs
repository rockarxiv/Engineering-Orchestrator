//! One conversation's thread, read once and asked many questions (`roles/conversationThread.ts`,
//! EO-552): which comments a run posted, what was filed under a comment, which run a card came
//! from and what that run returned.
//!
//! Held for one view and no longer, as the TypeScript holds it: it is what the thread said when
//! it was read. The run behind several cards is read once, and its answer parsed once per schema.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, Thrown, comments, runs};

use super::outputs::respond_message;
use super::{field, template, text};

/// A schema a run's answer is read through (`ZodType`), by name: `safeParse`'s data where it
/// passes, else `None`.
#[derive(Clone, Copy)]
pub struct Schema {
    pub name: &'static str,
    pub parse: fn(&Value) -> Option<Value>,
}

/// `RespondOutputSchema`: `{ message }`, a non-empty string, and nothing else kept.
pub const RESPOND_OUTPUT: Schema = Schema {
    name: "RespondOutputSchema",
    parse: |value| respond_message(value).map(|message| json!({ "message": message })),
};

/// `parsedResultOf(result)`: what an answer holds under `parsed`, else the whole of it; `in` on a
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

/// `schema.safeParse(parsedResultOf(run?.result ?? null))`'s data, or `None`.
fn parsed_by(run: Option<&Value>, schema: Schema) -> Outcome<Option<Value>> {
    let result = run
        .and_then(|run| field(run, "result"))
        .unwrap_or(&Value::Null);
    Ok((schema.parse)(&parsed_result_of(result)?))
}

/// `ConversationThread`: the thread, oldest first by `(createdAt, id)`, and what has been asked of
/// it so far.
pub struct ConversationThread<'s> {
    store: &'s Store,
    /// Every comment of the conversation, oldest first.
    pub comments: Vec<Value>,
    by_run: OnceCell<HashMap<String, Vec<usize>>>,
    by_parent: OnceCell<HashMap<String, Vec<usize>>>,
    runs: RefCell<HashMap<String, Option<Value>>>,
    outputs: RefCell<HashMap<(&'static str, String), Option<Value>>>,
}

/// `inThreadOrder`: `createdAt`, then the id.
fn in_thread_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    let at = |comment: &Value| {
        field(comment, "createdAt")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    let by_time = at(a) - at(b);
    if by_time != 0.0 && !by_time.is_nan() {
        return if by_time < 0.0 {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
    }
    if crate::ported::js::utf16_cmp(
        text(a, "id").unwrap_or_default(),
        text(b, "id").unwrap_or_default(),
    ) == std::cmp::Ordering::Less
    {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    }
}

/// The comments of the thread that a key groups, in thread order.
fn grouped(
    comments: &[Value],
    key: impl Fn(&Value) -> Option<String>,
) -> HashMap<String, Vec<usize>> {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, comment) in comments.iter().enumerate() {
        if let Some(key) = key(comment) {
            groups.entry(key).or_default().push(index);
        }
    }
    groups
}

/// `threadOf(db, conversationId, read?)`: the thread, from comments already read or read here.
pub fn thread_of<'s>(
    store: &'s Store,
    conversation_id: &str,
    read: Option<Vec<Value>>,
) -> Outcome<ConversationThread<'s>> {
    let mut comments = match read {
        Some(read) => read,
        None => comments::list_comments_for_item(store, conversation_id)?,
    };
    comments.sort_by(in_thread_order);
    Ok(ConversationThread {
        store,
        comments,
        by_run: OnceCell::new(),
        by_parent: OnceCell::new(),
        runs: RefCell::new(HashMap::new()),
        outputs: RefCell::new(HashMap::new()),
    })
}

impl ConversationThread<'_> {
    /// `find(commentId)`: one comment of this thread.
    pub fn find(&self, comment_id: &str) -> Option<&Value> {
        self.comments
            .iter()
            .rev()
            .find(|comment| text(comment, "id") == Some(comment_id))
    }

    /// `agentCommentsOf(runId)`: what the agent posted on this run here, in posting order.
    pub fn agent_comments_of(&self, run_id: Option<&str>) -> Vec<&Value> {
        let Some(run_id) = run_id else {
            return Vec::new();
        };
        let by_run = self.by_run.get_or_init(|| {
            grouped(&self.comments, |comment| {
                if text(comment, "authorType") != Some("agent") {
                    return None;
                }
                match field(comment, "runId") {
                    None | Some(Value::Null) => None,
                    run => Some(template(run)),
                }
            })
        });
        by_run
            .get(run_id)
            .map(|indices| indices.iter().map(|index| &self.comments[*index]).collect())
            .unwrap_or_default()
    }

    /// `under(commentId)`: what was filed directly under this comment, oldest first.
    pub fn under(&self, comment_id: &str) -> Vec<&Value> {
        let by_parent = self.by_parent.get_or_init(|| {
            grouped(&self.comments, |comment| match field(comment, "parentId") {
                None | Some(Value::Null) => None,
                parent => Some(template(parent)),
            })
        });
        by_parent
            .get(comment_id)
            .map(|indices| indices.iter().map(|index| &self.comments[*index]).collect())
            .unwrap_or_default()
    }

    /// `run(runId)`: the run, read once however many cards ask.
    pub fn run(&self, run_id: Option<&str>) -> Outcome<Option<Value>> {
        let Some(run_id) = run_id else {
            return Ok(None);
        };
        if let Some(held) = self.runs.borrow().get(run_id) {
            return Ok(held.clone());
        }
        let read = runs::get_run(self.store, run_id)?;
        self.runs
            .borrow_mut()
            .insert(run_id.to_owned(), read.clone());
        Ok(read)
    }

    /// `output(runId, schema)`: what the run returned, parsed by this schema once.
    pub fn output(&self, run_id: Option<&str>, schema: Schema) -> Outcome<Option<Value>> {
        let Some(run_id) = run_id else {
            return Ok(None);
        };
        let key = (schema.name, run_id.to_owned());
        if let Some(held) = self.outputs.borrow().get(&key) {
            return Ok(held.clone());
        }
        let run = self.run(Some(run_id))?;
        let parsed = parsed_by(run.as_ref(), schema)?;
        self.outputs.borrow_mut().insert(key, parsed.clone());
        Ok(parsed)
    }
}

/// `outputOf(db, runId, schema, thread?)`: from the thread where the caller has one.
pub fn output_of(
    store: &Store,
    run_id: Option<&str>,
    schema: Schema,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    if let Some(thread) = thread {
        return thread.output(run_id, schema);
    }
    let Some(run_id) = run_id else {
        return Ok(None);
    };
    parsed_by(runs::get_run(store, run_id)?.as_ref(), schema)
}

/// `runOf(db, runId, thread?)`: the run, from the thread where the caller has one.
pub fn run_of(
    store: &Store,
    run_id: Option<&str>,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    if let Some(thread) = thread {
        return thread.run(run_id);
    }
    match run_id {
        None => Ok(None),
        Some(run_id) => runs::get_run(store, run_id),
    }
}
