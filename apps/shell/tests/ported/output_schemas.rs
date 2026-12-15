//! Output schemas and result validation as the core answers them
//! (rust/eo-core/src/core/output_schemas, rust/W8.md R4) against what the TypeScript backend's
//! `packAnswers` answers (`shell/coreLoop.ts`'s `registryAnswers`), recorded by
//! `apps/desktop/src/main/shell/ported.outputSchemas.test.ts`: every distinct
//! `registry.outputSchemaFor` and `registry.validateActionResult` the scenarios asked, a few of
//! each kind, and the cases made there beside them — a result refused for a wrong type, a missing
//! field, a string too long by code points, an enum or discriminator missed, a nested field; a
//! role's own definition read by ajv; a composed intake and decomposition.
//!
//! A case the recorder marks `node` is one the core must hand on — a scenario chat's refinements,
//! a decomposition's graph, a definition outside what the core reads, a trial proposing actions —
//! and it must reach Node unchanged. Every other case must be answered here, as the TypeScript
//! answered it, down to the order of its keys (a provider is handed the schema as text, and a
//! result goes on to be written), or refused in its words where it threw (an item that is not
//! there).

use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::registry_answers::CorePack;
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};
use std::cell::RefCell;

use super::common;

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

/// A recorded string.
fn text_of(value: &Value) -> String {
    value.as_str().expect("a string").to_owned()
}

/// Nothing is pushed or asked while a schema is read.
struct Silent;

impl Pusher for Silent {
    fn push(&self, channel: &str, _: Value) {
        panic!("a schema pushed {channel}")
    }

    fn effect(&self, effect: Value) {
        panic!("a schema announced {effect}")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("a schema asked {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("a schema handed {} back", request.channel)
    }
}

#[test]
fn schemas_and_results_are_answered_as_the_typescript_backend_did() {
    let recorded = common::fixture("ported-output-schemas.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let (mut answered_here, mut refused_here) = (Vec::new(), 0);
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
        for rust_pack in [false, true] {
            let pack = CorePack::new(
                Rc::clone(&node) as Rc<dyn Pack>,
                Rc::clone(&store),
                rust_pack,
            );
            let answered =
                runtime.block_on(pack.call("registry", method, case["args"].clone(), None));
            let handed = node.0.borrow_mut().drain(..).collect::<Vec<_>>();
            if case["node"] == Value::Bool(true) {
                assert_eq!(answered, Ok(json!(HANDED_ON)), "{what}: answered here");
                assert_eq!(
                    handed,
                    [(
                        "registry".to_owned(),
                        method.to_owned(),
                        case["args"].clone()
                    )],
                    "{what}: handed on changed"
                );
                continue;
            }
            assert!(handed.is_empty(), "{what}: handed on");
            // What the TypeScript throws (an item that is not there), the core says itself.
            if let Some(thrown) = case.get("thrown") {
                assert_eq!(answered, Err(text_of(thrown)), "{what}: the throw");
                continue;
            }
            let answered = answered.unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(answered, case["answer"], "{what}");
            // Down to the key order: serde_json keeps it (`preserve_order`).
            assert_eq!(
                serde_json::to_string(&answered).expect("text"),
                serde_json::to_string(&case["answer"]).expect("text"),
                "{what}: in another order"
            );
            if answered["ok"] == Value::Bool(false) {
                refused_here += 1;
            }
            answered_here.push(method.to_owned());
        }
    }
    for method in ["outputSchemaFor", "validateActionResult"] {
        assert!(
            answered_here.iter().any(|answered| answered == method),
            "{method} was never answered here"
        );
    }
    assert!(refused_here > 0, "no result was refused here");
}
