//! The registry the core folds and answers (rust/eo-core/src/core/supervisor/registry_answers.rs,
//! rust/W8.md R1) against what the TypeScript backend's `packAnswers` answers
//! (`shell/coreLoop.ts`'s `registryAnswers`), recorded by
//! `apps/desktop/src/main/shell/ported.registryFold.test.ts` from every `registry.*` call the
//! scenarios made, each with the rows it read.
//!
//! A call the core answers itself must answer as the TypeScript did. A call it hands to Node —
//! a pack's code (`resolveNextState`; `outputSchemaFor` and `validateActionResult` where the core
//! cannot read the schema, since R4), or a question
//! whose answer turns on what ajv compiles — must reach Node unchanged, the same method with the
//! same arguments, so the answer is the TypeScript's by construction. Each method the scenarios ask
//! that the core answers is answered natively in at least one case.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::registry_answers::CorePack;
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// What reached Node, and the answer it gives: a marker no TypeScript answer is.
#[derive(Default)]
struct Node(RefCell<Vec<(String, String, Value)>>);

const HANDED_ON: &str = "handed to Node";

impl Pack for Node {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        self.0
            .borrow_mut()
            .push((kind.to_owned(), method.to_owned(), args));
        Box::pin(std::future::ready(Ok(json!(HANDED_ON))))
    }
}

/// Nothing is pushed or asked while the registry is read.
struct Silent;

impl Pusher for Silent {
    fn push(&self, channel: &str, _: Value) {
        panic!("the registry pushed {channel}")
    }

    fn effect(&self, effect: Value) {
        panic!("the registry announced {effect}")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("the registry asked {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("the registry handed {} back", request.channel)
    }
}

/// The methods the core answers from the fold and the rows whenever it can vouch.
const NATIVE: [&str; 9] = [
    "builtin",
    "dispatchRefusal",
    "reusesThreadPerItem",
    "definedActionFor",
    "actionLearningReviewed",
    "packMeaningInForce",
    "proposedActionsProblem",
    // rust/W8.md R4, replayed case by case in `output_schemas.rs`.
    "outputSchemaFor",
    "validateActionResult",
];

/// What the core answers always, with nothing it could not vouch for (`proposedActionsProblem`
/// since rust/W8.md LD-1).
const ALWAYS: [&str; 3] = ["builtin", "dispatchRefusal", "proposedActionsProblem"];

#[test]
fn the_registry_answers_as_the_typescript_backend_did() {
    let recorded = common::fixture("ported-registry-fold.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    // By method: how often the core answered, and how often it handed the call on.
    let mut tally: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for case in cases {
        let what = case["what"].as_str().unwrap_or_default();
        let method = case["method"].as_str().expect("a method");
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::new(ManualClock::new(0)) as _,
                Arc::new(Silent) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = Rc::new(Store::new(
            writer,
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let node = Rc::new(Node::default());
        // With the developer pack in Rust and without it: the registry is the core's either way.
        for rust_pack in [false, true] {
            let pack = CorePack::new(
                Rc::clone(&node) as Rc<dyn Pack>,
                Rc::clone(&store),
                rust_pack,
            );
            let answered =
                runtime.block_on(pack.call("registry", method, case["args"].clone(), None));
            let handed = node.0.borrow_mut().drain(..).collect::<Vec<_>>();
            let entry = tally.entry(method.to_owned()).or_default();
            if answered == Ok(json!(HANDED_ON)) {
                assert_eq!(
                    handed,
                    [(
                        "registry".to_owned(),
                        method.to_owned(),
                        case["args"].clone()
                    )],
                    "{what}: handed on changed"
                );
                assert!(!ALWAYS.contains(&method), "{what}: {method} was handed on");
                // An item or agent that is not there is the core's to say since LD-1, as is a
                // scenario chat's result that parses.
                assert!(
                    !case
                        .get("thrown")
                        .and_then(Value::as_str)
                        .is_some_and(|thrown| thrown.ends_with(" not found")),
                    "{what}: what is not there was handed on"
                );
                assert!(
                    !(rust_pack
                        && method == "validateActionResult"
                        && case["args"]["action"] == "scenario"
                        && case["answer"]["ok"] == Value::Bool(true)),
                    "{what}: a scenario result that parses was handed on"
                );
                entry.1 += 1;
            } else {
                assert!(handed.is_empty(), "{what}: answered and handed on");
                let expected = case.get("thrown").map_or_else(
                    || Ok(case["answer"].clone()),
                    |thrown| Err(thrown.as_str().unwrap_or_default().to_owned()),
                );
                assert_eq!(answered, expected, "{what}");
                assert!(NATIVE.contains(&method), "{what}: {method} answered here");
                entry.0 += 1;
            }
        }
    }
    for (method, (answered, _)) in &tally {
        if NATIVE.contains(&method.as_str()) {
            assert!(
                *answered > 0,
                "{method} was never answered by the core: {tally:?}"
            );
        }
    }
}
