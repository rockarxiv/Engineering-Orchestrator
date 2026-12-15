//! W7d S10a (rust/W7D.md): a side call from its first line to its row, against the TypeScript's
//! (`sideCalls/sideCall.ts`), replaying `tests/fixtures/ported-side-calls.json` (recorded by
//! `apps/desktop/src/main/shell/ported.sideCalls.test.ts`) through the core's side caller
//! (`eo_shell::core::supervisor::side_call`) on the case's scripted runtime: what each call
//! answered, the one `side_calls` row it wrote, what the backend was asked, whether a global slot
//! was taken and for how long, and every plan reading passed on. Beside them, the memory answers'
//! JSON Schemas and the extraction's system prompt, word for word.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::memory::answers;
use eo_shell::core::memory::extraction::MEMORY_EXTRACT_SYSTEM;
use eo_shell::core::providers::client::TurnOptions;
use eo_shell::core::store::Outcome;
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::core::supervisor::side_call::{
    SideCallProvider, SideCallRequest, SideCallRuntime, SideCallStream, SideCaller,
    SideCallerOptions,
};
use eo_shell::core::supervisor::side_call_slots::{
    AbortSignal, SideCallSlots, SideCallSlotsOptions,
};
use eo_shell::core::timers::TokioTimers;
use serde_json::{Map, Value, json};

use super::common;

/// The case's stream, as the fake provider yields it.
struct Scripted {
    steps: RefCell<std::collections::VecDeque<Value>>,
}

impl SideCallStream for Scripted {
    fn next(&self) -> LocalFuture<Option<Result<Value, String>>> {
        let step = self.steps.borrow_mut().pop_front();
        Box::pin(std::future::ready(step.map(
            |step| match step.get("throw") {
                Some(thrown) => Err(thrown.as_str().unwrap_or_default().to_owned()),
                None => Ok(step),
            },
        )))
    }

    fn finish(&self) -> LocalFuture<()> {
        Box::pin(std::future::ready(()))
    }
}

struct Provider {
    events: Vec<Value>,
    asked: Rc<RefCell<Vec<Value>>>,
}

impl SideCallProvider for Provider {
    fn side_call(&self, opts: TurnOptions) -> Rc<dyn SideCallStream> {
        let mut data = opts.data.clone();
        if data.contains_key("cwd") {
            data.insert("cwd".into(), json!("<cwd>"));
        }
        data.insert("windDown".into(), json!(opts.wind_down.is_some()));
        self.asked.borrow_mut().push(Value::Object(data));
        Rc::new(Scripted {
            steps: RefCell::new(self.events.iter().cloned().collect()),
        })
    }
}

struct Runtime {
    case: Value,
    asked: Rc<RefCell<Vec<Value>>>,
}

fn ready<T: 'static>(value: T) -> LocalFuture<T> {
    Box::pin(std::future::ready(value))
}

fn optional(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

impl SideCallRuntime for Runtime {
    fn provider(&self, _: &str) -> Option<Rc<dyn SideCallProvider>> {
        (self.case["provider"] == json!(true)).then(|| {
            Rc::new(Provider {
                events: self.case["events"].as_array().cloned().unwrap_or_default(),
                asked: Rc::clone(&self.asked),
            }) as Rc<dyn SideCallProvider>
        })
    }
    fn small_model(&self, _: &str, _: AbortSignal) -> LocalFuture<Option<String>> {
        ready(optional(&self.case["smallModel"]))
    }
    fn default_model(&self, _: &str, _: AbortSignal) -> Option<LocalFuture<Option<String>>> {
        Some(ready(optional(&self.case["defaultModel"])))
    }
    fn signed_in(&self, _: &str, _: AbortSignal) -> Option<LocalFuture<bool>> {
        Some(ready(self.case["signedIn"] != json!(false)))
    }
    fn sign_in_unreachable(&self, _: &str) -> Option<String> {
        optional(&self.case["signInUnreachable"])
    }
}

/// The row as `recordSideCall` was handed it.
fn row_of(mine: &Value) -> Value {
    json!({
        "purpose": mine["purpose"],
        "projectId": mine["projectId"],
        "itemId": mine["itemId"],
        "runId": mine["runId"],
        "backend": mine["backend"],
        "model": mine["model"],
        "tokensIn": mine["totals"]["tokensIn"],
        "tokensOut": mine["totals"]["tokensOut"],
        "cacheReadTokens": mine["totals"]["cacheReadTokens"],
        "cacheWriteTokens": mine["totals"]["cacheWriteTokens"],
        "costMicrocents": mine["costMicrocents"],
        "forkMode": null,
        "forkFallbackReason": null,
        "startedAt": mine["startedAt"],
        "durationMs": mine["durationMs"],
        "outcome": mine["outcome"],
        "reason": mine["reason"],
    })
}

/// Numbers compared as JavaScript holds them.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, value)| y.get(key).is_some_and(|other| same(value, other)))
        }
        _ => a == b,
    }
}

fn request_of(recorded: &Value) -> SideCallRequest {
    let schema = match recorded["schema"].as_str() {
        Some("selection") => answers::selection(),
        _ => answers::extraction(),
    };
    let mut request = SideCallRequest::new(
        recorded["purpose"].as_str().unwrap_or_default(),
        recorded["backend"].as_str().unwrap_or_default(),
        schema,
        recorded["system"].as_str().unwrap_or_default(),
        recorded["input"].as_str().unwrap_or_default(),
        recorded["timeoutMs"].as_u64().unwrap_or(0),
    );
    request.model = recorded.get("model").cloned();
    request.item_id = optional(&recorded["itemId"]);
    request.project_id = optional(&recorded["projectId"]);
    request.inside_run_id = optional(&recorded["insideRunId"]);
    request.max_output_tokens = recorded["maxOutputTokens"].as_f64();
    if let Some(give_way) = recorded["giveWay"].as_bool() {
        request.give_way = Some(Rc::new(move || give_way));
    }
    request
}

fn replay(case: &Value) -> Map<String, Value> {
    let runtime_case = case["runtime"].clone();
    let now = case["now"].as_i64().expect("now");
    let asked = Rc::new(RefCell::new(Vec::new()));
    let rows = Rc::new(RefCell::new(Vec::new()));
    let quota = Rc::new(RefCell::new(Vec::new()));
    let held = Rc::new(RefCell::new(Vec::new()));
    let guards = runtime_case["guards"].clone();
    let spent = runtime_case["spent"].clone();
    let runs = runtime_case["runs"].clone();
    let timers = Arc::new(TokioTimers);
    let slots = SideCallSlots::new(
        SideCallSlotsOptions {
            limit: Box::new(|| 1.0),
            busy: Box::new(|| 0.0),
            poll_ms: None,
            on_release: None,
        },
        timers.clone(),
    );
    let options = SideCallerOptions {
        runtime: Rc::new(Runtime {
            case: runtime_case.clone(),
            asked: Rc::clone(&asked),
        }),
        guards: Rc::new(move || {
            Ok((
                guards["perItemBudgetCents"].as_f64(),
                guards["dailyBudgetCents"].as_f64(),
            ))
        }),
        spent_today: {
            let day = spent["day"].as_f64().unwrap_or(0.0);
            Rc::new(move |_| Ok(day))
        },
        spent_on_item: {
            let item = spent["item"].as_f64().unwrap_or(0.0);
            Rc::new(move |_: &str| Ok(item))
        },
        run_item: Rc::new(move |run_id: &str| -> Outcome<Option<String>> {
            Ok(runs[run_id]["itemId"].as_str().map(str::to_owned))
        }),
        record: {
            let rows = Rc::clone(&rows);
            Rc::new(move |row: Value| {
                rows.borrow_mut().push(row);
                Box::pin(std::future::ready(Ok(()))) as LocalFuture<Result<(), String>>
            })
        },
        quota: {
            let quota = Rc::clone(&quota);
            Rc::new(move |event: &Value| quota.borrow_mut().push(event.clone()))
        },
        slots: Some(slots.clone()),
        now: Rc::new(move || now),
        timers,
        work_directory: Rc::new(|| {
            Ok((
                "/tmp/eo-side-call-case".to_owned(),
                Box::new(|| {}) as Box<dyn FnOnce()>,
            ))
        }),
        wind_down_ms: 5_000,
        abort_grace_ms: 2_000,
    };
    let caller = SideCaller::new(options);
    let mut request = request_of(&case["request"]);
    {
        let held = Rc::clone(&held);
        request.on_slot_held = Some(Rc::new(move |ms| held.borrow_mut().push(json!(ms))));
    }
    let tokio = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let local = tokio::task::LocalSet::new();
    let result = local.block_on(&tokio, caller.side_call(request));
    assert_eq!(slots.held(), 0, "{}: the slot was given back", case["what"]);
    let mut mine = Map::new();
    mine.insert("result".into(), result);
    mine.insert(
        "rows".into(),
        Value::Array(rows.borrow().iter().map(row_of).collect()),
    );
    mine.insert("asked".into(), Value::Array(asked.borrow().clone()));
    mine.insert("held".into(), Value::Array(held.borrow().clone()));
    mine.insert("quota".into(), Value::Array(quota.borrow().clone()));
    mine
}

#[test]
fn a_side_call_does_what_the_typescript_side_call_does() {
    let recorded = common::fixture("ported-side-calls.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 30, "the recording holds its cases");
    let mut failures = Vec::new();
    for case in cases {
        let mine = replay(case);
        for key in ["result", "rows", "asked", "held", "quota"] {
            if !same(&mine[key], &case[key]) {
                failures.push(format!(
                    "{} — {key}:\n  ours   {}\n  theirs {}",
                    case["what"], mine[key], case[key]
                ));
            }
        }
        let acquired = case["slots"]["acquired"].as_u64().unwrap_or(0) as usize;
        if acquired != mine["held"].as_array().map_or(0, Vec::len) {
            failures.push(format!(
                "{} — a global slot taken {acquired} times",
                case["what"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_memory_answers_and_the_extraction_prompt_are_the_typescript_s() {
    let recorded = common::fixture("ported-side-calls.json");
    let constants = &recorded["constants"];
    assert_eq!(constants["selectionSchema"], answers::selection().json);
    assert_eq!(constants["extractionSchema"], answers::extraction().json);
    assert_eq!(
        constants["MEMORY_EXTRACT_SYSTEM"].as_str(),
        Some(MEMORY_EXTRACT_SYSTEM)
    );
}

#[test]
fn an_answer_is_read_back_as_zod_reads_it() {
    let parse = |schema: answers::AnswerSchema, answer: Value| -> Result<Value, String> {
        (schema.parse)(&answer).map_err(|issues| answers::issues_text(&issues))
    };
    assert_eq!(
        parse(
            answers::extraction(),
            json!({ "notes": [{ "scope": "a", "text": "b" }] })
        ),
        Ok(json!({ "notes": [{ "scope": "a", "text": "b", "replaces": [] }] }))
    );
    assert_eq!(
        parse(
            answers::extraction(),
            json!({ "notes": [{ "scope": "a", "text": "b", "replaces": null }] })
        ),
        Err("notes.0.replaces: Invalid input: expected array, received null".into())
    );
    assert_eq!(
        parse(answers::extraction(), json!({ "notes": [{ "text": 1, "scope": 2 }] })),
        Err("notes.0.scope: Invalid input: expected string, received number; notes.0.text: Invalid input: expected string, received number".into())
    );
    assert_eq!(
        parse(
            answers::selection(),
            json!({ "ids": ["1", "2", "3", "4", "5", "6", "7", "8", 9] })
        ),
        Err("ids: Too big: expected array to have <=8 items".into())
    );
    assert_eq!(
        parse(answers::selection(), json!(true)),
        Err("(answer): Invalid input: expected object, received boolean".into())
    );
}
