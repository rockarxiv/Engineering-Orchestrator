//! The writing half of the roles (rust/eo-core/src/core/roles, rust/CORE.md W7c) against what the
//! TypeScript's `roles/itemDependencies.ts`, `roles/refine.ts` (`applyApprovedProposal`) and
//! `roles/discussion.ts` (`resolvePlacement`, `proposedPipelineProblem`, `applyNewItem`,
//! `applyNewFeature`, and what they are built from) do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.rolesApply.test.ts`.
//!
//! As `roles.rs` replays the reading half: each case's rows are loaded into a database built from
//! the backend's own migrations; each call is made through the Rust roles on the Rust store, with
//! the clock stopped where the recording stopped it, and must return or throw what the TypeScript
//! did, announce what it announced and push what it pushed; and the case must leave every table
//! exactly as the TypeScript left it, byte for byte in every stored column. A call that names an
//! item reads it with the store first, as the recording's harness reads it with `getItem`. Ids
//! either side minted are renamed by order of first appearance.
//!
//! The developer pack's `reachedGateWarning` is answered from the table each call recorded of the
//! questions the TypeScript asked it, and the Rust must ask the same questions in the same order.
//! A call recorded with `rolledBackAnnouncements` (a plan the TypeScript wrote, announced and then
//! rolled back) is held to announcing nothing; everything else about it is held as recorded.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::roles::{dependency_change, discussion_apply, reads, refine_apply};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store, Thrown};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// What a call answered: a value, `undefined`, or what it threw.
type Answered = Outcome<Option<Value>>;

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `getItem(db, id)`, or the harness's own throw.
fn item(store: &Store, id: &str) -> Outcome<Value> {
    reads::get_item(store, id)?.ok_or_else(|| Thrown(format!("no item {id}")))
}

/// An item named by id inside an argument, read with the store.
fn item_at(store: &Store, id: &Value) -> Outcome<Value> {
    item(store, id.as_str().unwrap_or_default())
}

/// The questions the Rust asked the pack, answered from the recorded table in order.
struct Asked {
    table: Vec<Value>,
    asked: RefCell<Vec<Value>>,
}

impl Asked {
    fn new(table: &Value) -> Self {
        Self {
            table: table.as_array().cloned().unwrap_or_default(),
            asked: RefCell::new(Vec::new()),
        }
    }

    /// `reachedGateWarning(db, item, dependency, stepId)`, from the table: the answer the
    /// TypeScript got to the same question; a question it never asked is the Rust's mistake.
    fn answer(&self, item: &Value, dependency: &Value, step_id: &str) -> Outcome<Option<String>> {
        let question = json!({
            "item": item.get("key").cloned().unwrap_or(Value::Null),
            "dependency": dependency.get("key").cloned().unwrap_or(Value::Null),
            "stepId": step_id,
        });
        let index = self.asked.borrow().len();
        let mut asked = question.clone();
        let answered = self
            .table
            .iter()
            .find(|row| {
                row["item"] == question["item"]
                    && row["dependency"] == question["dependency"]
                    && row["stepId"] == question["stepId"]
            })
            .map(|row| row["returned"].clone());
        let Some(answered) = answered else {
            return Err(Thrown(format!(
                "reachedGateWarning was not asked {question} (question {index})"
            )));
        };
        asked["returned"] = answered.clone();
        self.asked.borrow_mut().push(asked);
        Ok(answered.as_str().map(str::to_owned))
    }
}

/// One recorded call, made through the roles.
fn call(store: &Store, asked: &Asked, function: &str, args: &[Value]) -> Answered {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let warn = |item: &Value, dependency: &Value, step: &str| asked.answer(item, dependency, step);
    let some = |value: Outcome<Value>| value.map(Some);
    let optional = |index: usize| args.get(index).and_then(Value::as_str);
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    match function {
        "judgeDependencyChange" => some(
            item(store, &t(0))
                .and_then(|item| dependency_change::judge_dependency_change(store, &item, a(1))),
        ),
        "applyDependencyChange" => {
            let plan = a(0);
            let read = || -> Outcome<Value> {
                let mut add = Vec::new();
                for edge in list(&plan["add"]) {
                    add.push(
                        json!({ "item": item_at(store, &edge["item"])?, "gate": edge["gate"] }),
                    );
                }
                let mut remove = Vec::new();
                for id in list(&plan["remove"]) {
                    remove.push(item_at(store, &id)?);
                }
                let mut update = Vec::new();
                for edge in list(&plan["update"]) {
                    update.push(json!({ "item": item_at(store, &edge["item"])?, "gate": edge["gate"], "before": edge["before"] }));
                }
                Ok(
                    json!({ "item": item_at(store, &plan["item"])?, "add": add, "remove": remove, "update": update }),
                )
            };
            some(read().and_then(|plan| {
                dependency_change::apply_dependency_change(store, &warn, &plan, &t(1))
            }))
        }
        "changeItemDependencies" => some(item(store, &t(0)).and_then(|item| {
            dependency_change::change_item_dependencies(store, &warn, &item, a(1), &t(2))
        })),
        "changeDependenciesOf" => some(dependency_change::change_dependencies_of(
            store,
            &warn,
            &t(0),
            a(1),
            &t(2),
            optional(3),
        )),
        "summariseDependencyChange" => {
            Ok(Some(dependency_change::summarise_dependency_change(a(0))))
        }
        "dependencyChangeHeader" => Ok(Some(Value::String(
            dependency_change::dependency_change_header(&t(0), &t(1), optional(2)),
        ))),
        "freedSentence" => Ok(Some(Value::String(dependency_change::freed_sentence(&t(
            0,
        ))))),
        "circularRefusal" => Ok(Some(Value::String(dependency_change::circular_refusal(
            &t(0),
            &t(1),
            &t(2),
        )))),
        "gateWarnings" => item(store, &t(0)).and_then(|item| {
            let mut edges = Vec::new();
            for edge in list(a(1)) {
                edges.push(json!({ "item": item_at(store, &edge["item"])?, "gate": edge["gate"] }));
            }
            dependency_change::gate_warnings(&warn, &item, &edges)
                .map(|warnings| Some(json!(warnings)))
        }),
        "warningLine" => Ok(Some(Value::String(dependency_change::warning_line(&t(0))))),
        "postGateWarnings" => item(store, &t(0)).and_then(|item| {
            let warnings: Vec<String> = list(a(1))
                .iter()
                .map(|warning| warning.as_str().unwrap_or_default().to_owned())
                .collect();
            dependency_change::post_gate_warnings(store, &item, &warnings).map(|()| None)
        }),
        "applyApprovedProposal" => some(item(store, &t(0)).and_then(|feature| {
            refine_apply::apply_approved_proposal(
                store,
                &warn,
                &feature,
                &list(a(1)),
                &refine_apply::Placement::of(a(2)),
                &list(a(3)),
            )
        })),
        "resolvePlacement" => some(discussion_apply::resolve_placement(
            store,
            a(0),
            a(1).as_str(),
            optional(2),
        )),
        "proposedPipelineProblem" => some(discussion_apply::proposed_pipeline_problem(
            store,
            a(0),
            a(1),
        )),
        "applyNewItem" => some(discussion_apply::apply_new_item(
            store,
            &warn,
            a(0),
            a(1),
            a(2).as_str(),
            &args.get(3).cloned().unwrap_or_else(|| json!({})),
        )),
        "applyNewFeature" => some(discussion_apply::apply_new_feature(
            store,
            &warn,
            a(0),
            a(1),
            a(2).as_str(),
            &args.get(3).cloned().unwrap_or_else(|| json!({})),
        )),
        "resolveDependsOn" => some(discussion_apply::resolve_depends_on(
            store,
            a(0),
            &list(a(1)),
        )),
        "addEdge" => item(store, &t(0)).and_then(|item| {
            let other = self::item(store, &t(1))?;
            let gate = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| json!({ "wait": "finished" }));
            dependency_change::add_edge(store, &item, &other, &gate)
                .map(|refused| Some(refused.map_or(Value::Null, Value::String)))
        }),
        "containerFiledAlone" => Ok(Some(Value::String(
            discussion_apply::container_filed_alone(a(0)["label"].as_str().unwrap_or_default()),
        ))),
        other => panic!("the roles have no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 19] = [
    "judgeDependencyChange",
    "applyDependencyChange",
    "changeItemDependencies",
    "changeDependenciesOf",
    "summariseDependencyChange",
    "dependencyChangeHeader",
    "freedSentence",
    "circularRefusal",
    "gateWarnings",
    "warningLine",
    "postGateWarnings",
    "applyApprovedProposal",
    "resolvePlacement",
    "proposedPipelineProblem",
    "applyNewItem",
    "applyNewFeature",
    "resolveDependsOn",
    "addEdge",
    "containerFiledAlone",
];

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every UUID inside a string, where it sits.
fn uuids_in(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at + 36 <= bytes.len() {
        if text.is_char_boundary(at)
            && text.is_char_boundary(at + 36)
            && is_uuid(&text[at..at + 36])
        {
            found.push((at, at + 36));
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

fn strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for (start, end) in uuids_in(text) {
                into.insert(text[start..end].to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Ids neither the rows nor the arguments held, renamed by first appearance, an object's keys
/// walked in sorted order so that the order the two sides wrote them in does not matter.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    let mut name = |id: &str| -> String {
        let index = names.iter().position(|seen| seen == id).unwrap_or_else(|| {
            names.push(id.to_owned());
            names.len() - 1
        });
        format!("<minted {index}>")
    };
    match value {
        Value::String(text) if known.contains(text) => value.clone(),
        Value::String(text) => {
            let mut out = String::new();
            let mut last = 0;
            for (start, end) in uuids_in(text) {
                let id = &text[start..end];
                out.push_str(&text[last..start]);
                if known.contains(id) {
                    out.push_str(id);
                } else {
                    out.push_str(&name(id));
                }
                last = end;
            }
            out.push_str(&text[last..]);
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), minted(&fields[key], known, names));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// The pushes a store made.
#[derive(Default)]
struct Pushed(std::sync::Mutex<Vec<Value>>);

impl Pusher for Pushed {
    fn push(&self, channel: &str, payload: Value) {
        if let Ok(mut pushes) = self.0.lock() {
            pushes.push(json!({ "channel": channel, "payload": payload }));
        }
    }

    fn effect(&self, effect: Value) {
        panic!("the store announced {effect} as a ported write would, rather than on its bus")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("the store asked {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("the store handed {} back", request.channel)
    }
}

/// What the recording holds a call to, from what the store did.
fn outcome(
    answered: Answered,
    fired: &[eo_shell::core::store::Fired],
    pushes: Vec<Value>,
) -> Value {
    let mut out = Map::new();
    match answered {
        Ok(Some(value)) => {
            out.insert("returned".into(), value);
        }
        Ok(None) => {
            out.insert("undefined".into(), Value::Bool(true));
        }
        Err(Thrown(message)) => {
            out.insert("threw".into(), Value::String(message));
        }
    }
    out.insert(
        "fired".into(),
        Value::Array(
            fired
                .iter()
                .map(eo_shell::core::store::Fired::recorded)
                .collect(),
        ),
    );
    out.insert(
        "effects".into(),
        Value::Array(
            fired
                .iter()
                .filter_map(eo_shell::core::store::Fired::announcement)
                .map(|announcement| announcement.to_effect())
                .collect(),
        ),
    );
    out.insert("pushes".into(), Value::Array(pushes));
    Value::Object(out)
}

/// The same from the recording.
fn recorded_outcome(call: &Value) -> Value {
    let mut out = Map::new();
    for key in [
        "returned",
        "undefined",
        "threw",
        "fired",
        "effects",
        "pushes",
    ] {
        if let Some(value) = call.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Value::Object(out)
}

#[test]
fn the_roles_write_what_the_typescript_roles_write() {
    let recorded = common::fixture("ported-roles-apply.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        names,
        FUNCTIONS.into_iter().collect(),
        "the recording and the replay name the same functions"
    );
    let tables: Vec<String> = recorded["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let cases = recorded["cases"].as_array().expect("cases");
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in cases {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let recorder = Rc::new(Recorder::default());
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let asked = Asked::new(&recorded_call["gateWarnings"]);
            let answered = call(&store, &asked, function, &args);
            let pushes = std::mem::take(&mut *pushed.0.lock().expect("pushes"));
            let mut mine = outcome(answered, &recorder.take(), pushes);
            mine["gateWarnings"] = Value::Array(asked.asked.take());
            let mut recorded_outcome = recorded_outcome(recorded_call);
            recorded_outcome["gateWarnings"] = recorded_call["gateWarnings"].clone();
            if recorded_call.get("rolledBackAnnouncements") == Some(&Value::Bool(true)) {
                // The TypeScript announced comments it then rolled back; nothing is announced here.
                recorded_outcome["fired"] = json!([]);
                recorded_outcome["effects"] = json!([]);
            }
            ours.push(mine);
            theirs.push(recorded_outcome);
            calls_made += 1;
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
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 100, "a recording of {calls_made} calls");
}
