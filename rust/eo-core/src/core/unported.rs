//! What W7c's ports ask of the TypeScript functions they call that are not ported yet
//! (rust/CORE.md, "W7 is developed in four dark sub-steps").
//!
//! `memory/` and `trials/` are orchestration over `db/repos` and a few other modules: the skills,
//! memories, trials and modules repositories, the attachments resolver, the section locks, the
//! workspace resolution, the assistant's agent. Those move in W7 too, most with the supervisor in
//! W7d, and until they do a ported function reaches them through [`Unported`]: one question per
//! call, named as the TypeScript function is named, with its arguments as JSON (the database left
//! out), answered with what it returned or threw.
//!
//! This is what W7b did with the engine's callbacks: the recordings materialise each answer as a
//! table ([`Table`]), and the replay holds the questions the Rust asks, in order, to the ones the
//! TypeScript asked. What W7a's `eo-store` already ports (`getItem`, `postComment`, `getRun`,
//! `listRunEvents`, `listMentionsForComment`, `readGuards`, …) is not asked: the ports call the
//! [`Store`] for it, on the same rows. At W7d's flip each question becomes a call to the Rust port
//! of the function it names.
//!
//! W7d S3 makes the database functions among those names ports of their own: `core::repo`, whose
//! `StoreUnported` answers each one it ports from the rows (with `transaction` and
//! `transaction.end` a real `BEGIN IMMEDIATE` and its end) and hands every other name on.
//!
//! An answer is JSON as `testing/unportedRecorder.ts` writes it: `undefined` is eo-js's
//! `{"$undefined": true}`, a `Map` and a `Set` are rust/RULES.md's `{"$map": [[k, v]..]}` and
//! `{"$set": [..]}`.

use std::cell::{Cell, RefCell};

use serde_json::{Value, json};

use super::store::{Outcome, Store, Thrown};

/// The functions a port asks of that are not ported yet.
pub trait Unported {
    /// `function(...args)`: what it returned (`{"$undefined": true}` for `undefined`), or threw.
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value>;
}

/// Whether a value is eo-js's `undefined`.
pub fn is_undefined(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.len() == 1 && fields.get("$undefined") == Some(&Value::Bool(true))
    })
}

/// What a W7c port reaches: the store, for what W7a ports, and the rest through [`Unported`].
#[derive(Clone, Copy)]
pub struct Deps<'a> {
    pub store: &'a Store,
    pub unported: &'a dyn Unported,
}

impl<'a> Deps<'a> {
    pub fn new(store: &'a Store, unported: &'a dyn Unported) -> Self {
        Self { store, unported }
    }

    /// An unported function's answer, as it returned it.
    pub fn ask(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        self.unported.call(function, args)
    }

    /// An unported function's answer where it may be `undefined` or `null`: `None` for either.
    pub fn find(&self, function: &str, args: Vec<Value>) -> Outcome<Option<Value>> {
        let answer = self.ask(function, args)?;
        Ok((!answer.is_null() && !is_undefined(&answer)).then_some(answer))
    }

    /// `db.transaction(work)` where the ported function opens one itself: asked as it begins
    /// (`transaction`) and as it ends (`transaction.end`, committed or rolled back), so the replay
    /// holds the questions inside it to the TypeScript's, and W7d runs them in one.
    pub fn transaction<T>(&self, work: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
        self.ask("transaction", Vec::new())?;
        match work() {
            Ok(done) => {
                self.ask("transaction.end", vec![json!("committed")])?;
                Ok(done)
            }
            Err(thrown) => {
                self.ask("transaction.end", vec![json!("rolledBack")])?;
                Err(thrown)
            }
        }
    }

    /// `getItem(db, id)`, which W7a ports.
    pub fn get_item(&self, id: &str) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| super::store::items::get_item(connection, id))
    }

    /// `Date.now()`.
    pub fn now(&self) -> i64 {
        self.store.now()
    }

    /// `uuidv7()`.
    pub fn new_id(&self) -> String {
        self.store.new_id()
    }

    /// `emitPush(channel, payload)`.
    pub fn push(&self, channel: &str, payload: Value) {
        self.store.push(channel, payload);
    }
}

/// A throw from a gated port's own `Result` (a pure crate's error), as the TypeScript would have
/// thrown it.
pub fn thrown(message: String) -> Thrown {
    Thrown(message)
}

/// The answers a recording materialised, given back in the order they were asked, and the
/// questions asked of it, kept for the replay to hold to the recording's.
pub struct Table {
    recorded: Vec<Value>,
    next: Cell<usize>,
    asked: RefCell<Vec<Value>>,
}

impl Table {
    /// The table of one call's questions, as `testing/unportedRecorder.ts` writes them:
    /// `{ fn, args, returned | undefined | threw }`.
    pub fn new(recorded: &[Value]) -> Self {
        Self {
            recorded: recorded.to_vec(),
            next: Cell::new(0),
            asked: RefCell::new(Vec::new()),
        }
    }

    /// Every question asked so far, `{ fn, args }`, in order.
    pub fn asked(&self) -> Vec<Value> {
        self.asked.borrow().clone()
    }
}

impl Unported for Table {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        let at = self.next.get();
        self.next.set(at + 1);
        self.asked
            .borrow_mut()
            .push(json!({ "fn": function, "args": args }));
        let Some(recorded) = self.recorded.get(at) else {
            return Err(Thrown(format!(
                "{function} was asked, question {at}, where the TypeScript asked no more"
            )));
        };
        if recorded["fn"] != function {
            return Err(Thrown(format!(
                "{function} was asked, question {at}, where the TypeScript asked {}",
                recorded["fn"]
            )));
        }
        if let Some(Value::String(message)) = recorded.get("threw") {
            return Err(Thrown(message.clone()));
        }
        Ok(recorded
            .get("returned")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value))
    }
}
