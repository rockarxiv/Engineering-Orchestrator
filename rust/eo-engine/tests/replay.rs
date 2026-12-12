//! The native engine held to the TypeScript (rust/CORE.md, W7b).
//!
//! `recordings/*.jsonl.br` are the calls `packages/engine`'s own suites and the edge-case corpus
//! made, recorded on the way through by `packages/engine/src/record/` (`pnpm --filter @eo/engine
//! record:native`): each call's arguments, every question each callback was asked with the
//! answer it gave, and what came back. This replays every one through the crate, answering
//! each callback from its table, and holds two things equal: what came back, and the questions
//! the callbacks were asked, in the order they were asked. A question the recording never
//! answered fails the call rather than being guessed at.
//!
//! `packages/engine/src/record/replay.test.ts` replays the same files through the TypeScript,
//! answering from the same tables, so the recordings are held to both sides.

use eo_engine::context::{
    self, AssembleContextInput, AssembleFollowUpContextInput, AssembleSeedContextInput,
    SectionRenderInput, SectionRenderer,
};
use eo_engine::pipeline_validation::{self, ValidatePipelineInput};
use eo_engine::scheduler::{self, EligibilityInput, TickInput, TouchesClaim, TouchesHoldsInput};
use eo_engine::{entry_rules, step_brief};
use eo_js::Js;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

#[derive(Deserialize)]
struct Recording {
    #[serde(rename = "fn")]
    function: String,
    case: String,
    input: Value,
    #[serde(default)]
    calls: BTreeMap<String, Vec<(Value, Value)>>,
    output: Option<Value>,
    error: Option<String>,
    session: Option<Vec<(String, Value, Value)>>,
}

fn recordings(family: &str) -> Vec<Recording> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("recordings")
        .join(format!("{family}.jsonl.br"));
    let packed = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut text = String::new();
    brotli_decompressor::Decompressor::new(packed.as_slice(), 1 << 16)
        .read_to_string(&mut text)
        .expect("a recording unpacks");
    let mut out = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let mut de = serde_json::Deserializer::from_str(line);
        de.disable_recursion_limit();
        let value = Value::deserialize(&mut de).expect("a recording is JSON");
        out.push(serde_json::from_value(value).expect("a recording has its fields"));
    }
    out
}

/// Equal as the TypeScript's values are: numbers by value, object keys in any order.
fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_json(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_json(v, w)))
        }
        _ => a == b,
    }
}

/// One call's callbacks, answered from its tables, with what was asked kept in order.
struct Tables<'r> {
    calls: &'r BTreeMap<String, Vec<(Value, Value)>>,
    asked: RefCell<BTreeMap<String, Vec<Value>>>,
}

impl<'r> Tables<'r> {
    fn new(calls: &'r BTreeMap<String, Vec<(Value, Value)>>) -> Self {
        Tables {
            calls,
            asked: RefCell::new(BTreeMap::new()),
        }
    }

    fn answer(&self, name: &str, question: Value) -> Result<Value, String> {
        let found = self
            .calls
            .get(name)
            .and_then(|table| table.iter().find(|(q, _)| same_json(q, &question)))
            .map(|(_, answer)| answer.clone());
        self.asked
            .borrow_mut()
            .entry(name.to_owned())
            .or_default()
            .push(question.clone());
        found.ok_or_else(|| {
            format!("{name} was asked {question}, which the recording never answered")
        })
    }

    /// Whether every callback was asked exactly what the TypeScript asked, in its order.
    fn same_questions(&self) -> Result<(), String> {
        let asked = self.asked.borrow();
        let names: std::collections::BTreeSet<&String> =
            self.calls.keys().chain(asked.keys()).collect();
        for name in names {
            let recorded: Vec<&Value> = self
                .calls
                .get(name)
                .map(|table| table.iter().map(|(q, _)| q).collect())
                .unwrap_or_default();
            let ours: Vec<&Value> = asked
                .get(name)
                .map(|q| q.iter().collect())
                .unwrap_or_default();
            if recorded.len() != ours.len()
                || recorded.iter().zip(&ours).any(|(a, b)| !same_json(a, b))
            {
                let at = recorded
                    .iter()
                    .zip(&ours)
                    .position(|(a, b)| !same_json(a, b))
                    .unwrap_or(recorded.len().min(ours.len()));
                return Err(format!(
                    "{name}: the TypeScript asked {} questions and this asked {}; they part at #{at}: recorded {}, asked {}",
                    recorded.len(),
                    ours.len(),
                    recorded.get(at).map_or("nothing".into(), |v| v.to_string()),
                    ours.get(at).map_or("nothing".into(), |v| v.to_string()),
                ));
            }
        }
        Ok(())
    }
}

fn arg(input: &Value, index: usize) -> Value {
    input
        .as_array()
        .and_then(|args| args.get(index))
        .cloned()
        .unwrap_or_else(eo_js::undefined_value)
}

/// Whether the recorded argument carried a callback at `name` (a `$fn` marker).
fn has_fn(input: &Value, name: &str) -> bool {
    input
        .get(name)
        .and_then(Value::as_object)
        .is_some_and(|o| o.contains_key("$fn"))
}

fn eligibility<'t>(raw: &Value, tables: &'t Tables<'_>) -> Result<EligibilityInput<'t>, String> {
    let mut input: EligibilityInput<'t> =
        serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    if has_fn(raw, "capacityKeyOf") {
        input.capacity_key_of = Some(Box::new(move |item: &Value| {
            tables.answer("capacityKeyOf", json!([item]))
        }));
    }
    if has_fn(raw, "dispatchGate") {
        input.dispatch_gate = Some(Box::new(move |item: &Value, step: &Value| {
            tables.answer("dispatchGate", json!([item, step]))
        }));
    }
    Ok(input)
}

fn undefined_to_none(value: Value) -> Option<Value> {
    if Js::of(&value).is_undefined() {
        None
    } else {
        Some(value)
    }
}

fn or_null(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Null)
}

fn to_json<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("an output serializes")
}

/// Runs one recorded call through the crate: what came back, and the session's results for the
/// two functions that hand back an object of methods.
fn run(recording: &Recording, tables: &Tables<'_>) -> Result<Value, String> {
    let input = &recording.input;
    match recording.function.as_str() {
        "tick" => {
            let raw = arg(input, 0);
            let mut tick: TickInput<'_> =
                serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
            tick.eligibility = eligibility(&raw, tables)?;
            Ok(to_json(scheduler::tick(&tick)?))
        }
        "dispatchBlocker" => {
            let facts = eligibility(&arg(input, 0), tables)?;
            Ok(or_null(scheduler::dispatch_blocker(
                &facts,
                &arg(input, 1),
            )?))
        }
        "dispatchBlockers" => {
            let facts = eligibility(&arg(input, 0), tables)?;
            Ok(to_json(scheduler::dispatch_blockers(&facts)?))
        }
        "hasDispatchableItem" => {
            let facts = eligibility(&arg(input, 0), tables)?;
            Ok(json!(scheduler::has_dispatchable_item(&facts)?))
        }
        "touchesHold" => {
            let claims: Vec<TouchesClaim> =
                serde_json::from_value(arg(input, 1)).map_err(|e| e.to_string())?;
            let related = |a: &Value, b: &Value| -> Result<bool, String> {
                Ok(Js::of(&tables.answer("related", json!([a, b]))?).truthy())
            };
            Ok(or_null(scheduler::touches_hold(
                &arg(input, 0),
                &claims,
                &related,
            )?))
        }
        "touchesHolds" => {
            let raw = arg(input, 0);
            let field = |name: &str| raw.get(name).cloned().unwrap_or(Value::Null);
            let holds_input = TouchesHoldsInput {
                items: serde_json::from_value(field("items")).map_err(|e| e.to_string())?,
                step_for: Box::new(|item: &Value| {
                    Ok(undefined_to_none(tables.answer("stepFor", json!([item]))?))
                }),
                dispatched_in: serde_json::from_value(field("dispatchedIn"))
                    .map_err(|e| e.to_string())?,
                claimed_in: match raw.get("claimedIn") {
                    Some(value) => {
                        Some(serde_json::from_value(value.clone()).map_err(|e| e.to_string())?)
                    }
                    None => None,
                },
                place_of: Box::new(|item: &Value| tables.answer("placeOf", json!([item]))),
                deps: serde_json::from_value(field("deps")).map_err(|e| e.to_string())?,
                waits_on_dependencies: if has_fn(&raw, "waitsOnDependencies") {
                    Some(Box::new(|item: &Value| {
                        let on = tables.answer("waitsOnDependencies", json!([item]))?;
                        Ok(on.as_array().cloned().unwrap_or_default())
                    }))
                } else {
                    None
                },
            };
            let mut holds = scheduler::touches_holds(holds_input)?;
            let mut results = Vec::new();
            for (method, argument, _) in recording.session.as_deref().unwrap_or_default() {
                results.push(if method == "holdOf" {
                    or_null(holds.hold_of(argument)?)
                } else {
                    holds.claim(argument)?;
                    Value::Null
                });
            }
            Ok(Value::Array(results))
        }
        "touchesHoldsOver" => {
            let facts = eligibility(&arg(input, 0), tables)?;
            let mut holds = scheduler::touches_holds_over(&facts)?;
            let mut results = Vec::new();
            for (method, argument, _) in recording.session.as_deref().unwrap_or_default() {
                results.push(if method == "holdOf" {
                    or_null(holds.hold_of(argument)?)
                } else {
                    holds.claim(argument)?;
                    Value::Null
                });
            }
            Ok(Value::Array(results))
        }
        "assembleContext" | "assembleFollowUpContext" | "assembleSeedContext" => {
            let raw = arg(input, 0);
            let renderers = renderers(&raw, tables)?;
            match recording.function.as_str() {
                "assembleContext" => {
                    let mut assemble: AssembleContextInput<'_> =
                        serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
                    assemble.section_renderers = renderers;
                    Ok(to_json(context::assemble_context(&assemble)?))
                }
                "assembleFollowUpContext" => {
                    let mut assemble: AssembleFollowUpContextInput<'_> =
                        serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
                    assemble.section_renderers = raw.get("sectionRenderers").map(|_| renderers);
                    Ok(to_json(context::assemble_follow_up_context(&assemble)?))
                }
                _ => {
                    let mut assemble: AssembleSeedContextInput<'_> =
                        serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
                    assemble.section_renderers = renderers;
                    Ok(to_json(context::assemble_seed_context(&assemble)?))
                }
            }
        }
        "validatePipeline" => {
            let validate: ValidatePipelineInput =
                serde_json::from_value(arg(input, 0)).map_err(|e| e.to_string())?;
            Ok(to_json(pipeline_validation::validate_pipeline(&validate)?))
        }
        "webhookReach" => {
            let module_of = |step: &Value| tables.answer("moduleOf", json!([step]));
            Ok(or_null(
                pipeline_validation::webhook_reach(
                    &arg(input, 0),
                    &arg(input, 1),
                    &module_of,
                    &arg(input, 3),
                )?
                .map(|reach| json!(reach)),
            ))
        }
        "outsideReachByStep" => Ok(pipeline_validation::outside_reach_by_step(&arg(input, 0))?),
        "entryRuleProblems" => Ok(json!(entry_rules::entry_rule_problems(
            &arg(input, 0),
            &arg(input, 1),
            &arg(input, 2),
            &arg(input, 3),
            &arg(input, 4),
        )?)),
        "briefProblems" => Ok(to_json(step_brief::brief_problems(
            &arg(input, 0),
            &arg(input, 1),
        )?)),
        other => Err(format!("no replay for {other}")),
    }
}

/// The renderers of an assembly's input: their data from the recording, each `render` answered
/// from the table the recorder kept under `sectionRenderers.<n>.render`.
fn renderers<'t>(raw: &Value, tables: &'t Tables<'_>) -> Result<Vec<SectionRenderer<'t>>, String> {
    let list = raw
        .get("sectionRenderers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for (index, renderer) in list.iter().enumerate() {
        let mut section: SectionRenderer<'t> =
            serde_json::from_value(renderer.clone()).map_err(|e| e.to_string())?;
        if has_fn(renderer, "render") {
            let name = format!("sectionRenderers.{index}.render");
            section.render = Some(Box::new(move |input: &SectionRenderInput<'_>| {
                let question = json!([serde_json::to_value(input).map_err(|e| e.to_string())?]);
                let answer = tables.answer(&name, question)?;
                Ok(match Js::of(&answer).kind() {
                    eo_js::Kind::Null => None,
                    _ => Some(Js::of(&answer).to_js_string()),
                })
            }));
        }
        out.push(section);
    }
    Ok(out)
}

/// The expected result of a call: its output, or the session's results.
fn expected(recording: &Recording) -> Value {
    match &recording.session {
        Some(session) => Value::Array(
            session
                .iter()
                .map(|(_, _, result)| result.clone())
                .collect(),
        ),
        None => recording.output.clone().unwrap_or(Value::Null),
    }
}

fn replay(family: &str) -> usize {
    let all = recordings(family);
    assert!(!all.is_empty(), "{family}: no recordings");
    let mut failures: Vec<String> = Vec::new();
    let mut by_function: BTreeMap<&str, usize> = BTreeMap::new();
    for recording in &all {
        *by_function.entry(recording.function.as_str()).or_default() += 1;
        let tables = Tables::new(&recording.calls);
        let outcome = run(recording, &tables);
        let problem = match (&recording.error, outcome) {
            (Some(_), Err(_)) => None,
            (Some(error), Ok(output)) => Some(format!(
                "the TypeScript threw {error:?}, this returned {output}"
            )),
            (None, Err(error)) => Some(format!("this failed: {error}")),
            (None, Ok(output)) if !same_json(&output, &expected(recording)) => Some(format!(
                "returned {}\n  recorded {}",
                truncate(&output),
                truncate(&expected(recording))
            )),
            (None, Ok(_)) => None,
        };
        let problem = problem.or_else(|| tables.same_questions().err());
        if let Some(problem) = problem {
            failures.push(format!(
                "{} — {}: {problem}",
                recording.function, recording.case
            ));
        }
    }
    eprintln!("{family}: {} calls replayed {by_function:?}", all.len());
    assert!(
        failures.is_empty(),
        "{family}: {} of {} calls differ from the TypeScript:\n{}",
        failures.len(),
        all.len(),
        failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    all.len()
}

fn truncate(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 1500 {
        format!("{}…", &text[..text.floor_char_boundary(1500)])
    } else {
        text
    }
}

#[test]
fn the_scheduler_answers_as_the_typescript_did() {
    replay("scheduler");
}

#[test]
fn the_context_assemblies_answer_as_the_typescript_did() {
    replay("context");
}

#[test]
fn pipeline_validation_answers_as_the_typescript_did() {
    replay("pipeline");
}

#[test]
fn a_question_nobody_recorded_fails_rather_than_guesses() {
    let calls = BTreeMap::from([(
        "capacityKeyOf".to_owned(),
        vec![(json!([{ "id": "a" }]), json!("x"))],
    )]);
    let tables = Tables::new(&calls);
    assert_eq!(
        tables.answer("capacityKeyOf", json!([{ "id": "a" }])),
        Ok(json!("x"))
    );
    assert!(
        tables
            .answer("capacityKeyOf", json!([{ "id": "b" }]))
            .is_err()
    );
    assert!(tables.same_questions().is_err());
    let _: Map<String, Value> = Map::new();
}
