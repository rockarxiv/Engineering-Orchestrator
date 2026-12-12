//! A `tools/call` as the core runs it (rust/W8.md M1b and M1c, `eo_core::core::mcp::tools` and
//! `runs`) against what the TypeScript backend answers the core's `ask mcpTool` with
//! (`ported-mcp-tools.json`, recorded by apps/desktop/src/main/shell/ported.mcpTools.test.ts).
//!
//! Each **call** is the ask the core would have handed the backend, run through [`tools::answer`]
//! with a host that answers every channel from the recording: each dispatch must be to the channel
//! the TypeScript reached, with the payload it sent (stamps included), in order, and all of them
//! asked. The administrative host's rule answers as recorded and must be asked the same; what it
//! observed, and which calls `recordToolCall` was told of, must be the same; and the result must be
//! the one the SDK's `CallToolResultSchema` handed on, or fail where the TypeScript threw.
//!
//! Each **aliasUse** transition is `recordToolCall`'s setting before and after one call at a fixed
//! time, through [`alias_use::after`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use eo_shell::core::mcp::alias_use;
use eo_shell::core::mcp::tools::{self, Call, Host, Pending};
use serde_json::{Value, json};

use super::common;

/// The channels and the administrative host's rules, answered from one recorded call.
struct Scripted {
    what: String,
    dispatches: RefCell<VecDeque<Value>>,
    refuses: Value,
    refused: RefCell<Vec<Value>>,
    observed: RefCell<Vec<Value>>,
    noted: RefCell<Vec<Value>>,
    problems: RefCell<Vec<String>>,
}

impl Host for Scripted {
    fn dispatch(&self, channel: &str, payload: Option<Value>) -> Pending<Value> {
        let Some(expected) = self.dispatches.borrow_mut().pop_front() else {
            self.problems.borrow_mut().push(format!(
                "asked {channel} with {payload:?}, which the TypeScript never asked"
            ));
            return Box::pin(async {
                json!({ "ok": false, "error": { "message": "unscripted" } })
            });
        };
        if expected["channel"] != channel {
            self.problems.borrow_mut().push(format!(
                "asked {channel} where the TypeScript asked {}",
                expected["channel"]
            ));
        }
        if !same_payload(&expected, payload.as_ref()) {
            self.problems.borrow_mut().push(format!(
                "asked {channel} with {} where the TypeScript sent {}",
                payload.map_or_else(|| "nothing".to_owned(), |payload| payload.to_string()),
                expected
                    .get("payload")
                    .map_or_else(|| "nothing".to_owned(), Value::to_string)
            ));
        }
        let answer = expected["answer"].clone();
        Box::pin(async move { answer })
    }

    fn refuse(&self, tool: &str, args: &Value) -> Result<Option<String>, String> {
        self.refused
            .borrow_mut()
            .push(json!({ "tool": tool, "args": args }));
        match &self.refuses {
            Value::String(refusal) => Ok(Some(refusal.clone())),
            Value::Object(thrown) => Err(thrown["throws"].as_str().unwrap_or("").to_owned()),
            _ => Ok(None),
        }
    }

    fn observe(&self, tool: &str, args: &Value, data: &Value) {
        self.observed
            .borrow_mut()
            .push(json!({ "tool": tool, "args": args, "data": data }));
    }

    fn record(&self, client: &str, tool: &str) {
        self.noted
            .borrow_mut()
            .push(json!({ "client": client, "tool": tool }));
    }
}

/// The payload the TypeScript sent, but for the keys its channel fills in itself (`defaulted`): a
/// tool whose arguments are renamed parses them with its channel's schema before it dispatches,
/// and the core leaves that to the channel's own check.
fn same_payload(expected: &Value, payload: Option<&Value>) -> bool {
    let sent = expected.get("payload");
    if sent == payload {
        return true;
    }
    let (Some(Value::Object(sent)), Some(Value::Object(given)), Some(Value::Array(defaulted))) =
        (sent, payload, expected.get("defaulted"))
    else {
        return false;
    };
    let mut filled = given.clone();
    for key in defaulted.iter().filter_map(Value::as_str) {
        if !filled.contains_key(key)
            && let Some(value) = sent.get(key)
        {
            filled.insert(key.to_owned(), value.clone());
        }
    }
    &filled == sent
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(future)
}

#[test]
fn every_call_is_answered_as_the_typescript_answers_it() {
    let fixture = common::fixture("ported-mcp-tools.json");
    let calls = fixture["calls"].as_array().expect("calls");
    assert!(calls.len() > 100, "{} calls recorded", calls.len());
    let mut failures = Vec::new();
    for recorded in calls {
        let what = recorded["what"].as_str().unwrap_or("").to_owned();
        let host = Rc::new(Scripted {
            what: what.clone(),
            dispatches: RefCell::new(
                recorded["dispatches"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into(),
            ),
            refuses: recorded["refuses"].clone(),
            refused: RefCell::new(Vec::new()),
            observed: RefCell::new(Vec::new()),
            noted: RefCell::new(Vec::new()),
            problems: RefCell::new(Vec::new()),
        });
        let call = Call::from_ask(&recorded["ask"]).expect("an ask the core reads");
        let answered = block_on(tools::answer(call, Rc::clone(&host) as Rc<dyn Host>));
        let mut problems = host.problems.borrow().clone();
        match (&answered, recorded.get("throws")) {
            (Err(_), Some(_)) => {}
            (Ok(result), None) => {
                if result != &recorded["result"] {
                    problems.push(format!(
                        "answered {result}\n  where the TypeScript answered {}",
                        recorded["result"]
                    ));
                }
            }
            (Err(error), None) => {
                problems.push(format!("failed ({error}) where the TypeScript answered"))
            }
            (Ok(result), Some(_)) => {
                problems.push(format!("answered {result} where the TypeScript threw"))
            }
        }
        if !host.dispatches.borrow().is_empty() {
            problems.push(format!(
                "never asked {} of what the TypeScript asked",
                host.dispatches.borrow().len()
            ));
        }
        for (field, seen) in [
            ("refused", &host.refused),
            ("observed", &host.observed),
            ("noted", &host.noted),
        ] {
            if Value::Array(seen.borrow().clone()) != recorded[field] {
                problems.push(format!(
                    "{field} {}\n  where the TypeScript {field} {}",
                    Value::Array(seen.borrow().clone()),
                    recorded[field]
                ));
            }
        }
        if !problems.is_empty() {
            failures.push(format!("{}:\n  {}", host.what, problems.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} calls differ:\n{}",
        failures.len(),
        calls.len(),
        failures.join("\n")
    );
}

#[test]
fn which_name_a_client_called_is_noted_as_the_typescript_notes_it() {
    let fixture = common::fixture("ported-mcp-tools.json");
    let transitions = fixture["aliasUse"].as_array().expect("aliasUse");
    assert!(!transitions.is_empty());
    for transition in transitions {
        let after = alias_use::after(
            transition.get("stored"),
            transition["client"].as_str().expect("client"),
            transition["tool"].as_str().expect("tool"),
            transition["now"].as_f64().expect("now"),
        );
        assert_eq!(after, transition["after"], "{transition}");
    }
}
