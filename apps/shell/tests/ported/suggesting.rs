//! W8 LD-2's suggestion channels (`core::channels::pipelines::suggesting`) against what the
//! TypeScript does.
//!
//! `apps/desktop/src/main/shell/ported.suggesting.test.ts` records `ported-suggesting.json`:
//! `pipelines:suggest` and `suggestions:create` registered as `ipc/handlers.ts` registers them and
//! asked through `dispatchIpc`, a desktop's organisation stood in for by a script (signed in or
//! not, what its record answers each request) whose every request is kept. Here each call is
//! answered by the core's channel over the same rows with the same script, and both must answer,
//! send, push and write the same.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::pipelines::suggesting::{self, Answered, Organisation};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

/// The case's organisation: signed in or not, its record's answers in order (the last repeats),
/// and every request it was sent.
struct Scripted {
    signed_in: bool,
    answers: Vec<Value>,
    sent: RefCell<Vec<Value>>,
    /// How many requests the case has sent, which picks the answer.
    asked: std::cell::Cell<usize>,
}

impl Organisation for Scripted {
    fn signed_in(&self) -> bool {
        self.signed_in
    }

    fn send(&self, payload: Value) -> LocalFuture<Result<Value, String>> {
        self.sent
            .borrow_mut()
            .push(json!({ "channel": "suggestions:create", "payload": payload }));
        let asked = self.asked.get();
        self.asked.set(asked + 1);
        let answer = self
            .answers
            .get(asked.min(self.answers.len().saturating_sub(1)))
            .cloned()
            .expect("the case scripts an answer");
        Box::pin(std::future::ready(Ok(answer)))
    }
}

/// A migrated database holding exactly a case's rows.
fn arranged(tables: &[String], rows: &Value) -> rusqlite::Connection {
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    for table in tables {
        connection
            .execute(&format!("DELETE FROM \"{table}\""), [])
            .expect("an emptied table");
    }
    common::load(&connection, rows);
    connection
        .execute_batch("PRAGMA foreign_keys = ON")
        .expect("foreign keys on");
    connection
}

#[test]
fn a_change_is_suggested_and_filed_as_the_typescript_suggests_and_files_it() {
    let recording = common::fixture("ported-suggesting.json");
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let mut answered = HashSet::new();
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                arranged(&tables, &case["tables"]),
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = Rc::new(Store::new(
            Arc::clone(&writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let organisation = Rc::new(Scripted {
            signed_in: case["organisation"]["signedIn"] == json!(true),
            answers: case["organisation"]["answers"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            sent: RefCell::new(Vec::new()),
            asked: std::cell::Cell::new(0),
        });

        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        strings(&case["organisation"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("a channel");
            answered.insert(channel.to_owned());
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            pushed.0.lock().expect("pushes").clear();
            organisation.sent.borrow_mut().clear();
            let result = match runtime.block_on(
                suggesting::answer_later(
                    Rc::clone(&store),
                    Rc::clone(&organisation) as Rc<dyn Organisation>,
                    channel,
                    call.get("payload"),
                )
                .unwrap_or_else(|| panic!("{channel} is answered here")),
            ) {
                Answered::Envelope(answer) => answer,
                Answered::HandBack => panic!("{what}: {channel} was handed back"),
            };
            ours.push(json!({
                "result": result,
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "sent": std::mem::take(&mut *organisation.sent.borrow_mut()),
            }));
            theirs.push(json!({
                "result": call["result"],
                "pushes": call["pushes"],
                "sent": call["sent"],
            }));
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut their_names,
        );
        for (index, (mine, recorded)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            for part in ["result", "pushes", "sent"] {
                assert_eq!(
                    mine[part], recorded[part],
                    "{what}, call {index} ({}): {part}",
                    case["calls"][index]["channel"]
                );
            }
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    for channel in recording["channels"].as_array().expect("channels") {
        assert!(
            answered.contains(channel.as_str().unwrap_or_default()),
            "{channel} was never replayed"
        );
    }
}
