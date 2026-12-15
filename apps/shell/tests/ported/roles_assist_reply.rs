//! What an assistant's turn posts and the cards it leaves (rust/eo-core/src/core/roles/assist_reply.rs,
//! assist_drafts.rs, assist_cards.rs, assist_output.rs; rust/CORE.md W7c) against what
//! `roles/assist.ts` and `roles/assistCards.ts` do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.rolesAssistReply.test.ts`.
//!
//! Replayed as `roles_build.rs` replays the scenario chat: each case's rows loaded into a database
//! built from the backend's own migrations; each call made through the Rust on the Rust store with
//! the clock stopped where the recording stopped it, the questions it asks of what is not ported
//! yet answered from the recording's table; and held to what the TypeScript returned or threw,
//! asked, announced and pushed, and to every table the TypeScript left. An argument that names an
//! item or a comment by id is read first, as the recording's harness reads it, and a thread flag
//! reads the conversation's thread before the call. Ids either side minted are renamed by order of
//! first appearance.

use std::collections::{BTreeSet, HashSet};

use eo_shell::core::roles::conversation_thread::{self, ConversationThread};
use eo_shell::core::roles::{assist_cards, assist_drafts, assist_output, assist_reply};
use eo_shell::core::store::{Fired, Outcome, Store, Thrown, comments};
use eo_shell::core::unported::{Deps, Table};
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, questions, store_for, strings};

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The item a call names, read by id as `getItem` reads it (or the harness's throw).
fn item(store: &Store, id: &str) -> Outcome<Value> {
    eo_shell::core::roles::reads::get_item(store, id)?
        .ok_or_else(|| Thrown(format!("no item {id}")))
}

/// The comment a call names, read by id as `getComment` reads it.
fn comment(store: &Store, id: &str) -> Outcome<Value> {
    comments::get_comment(store, id)?.ok_or_else(|| Thrown(format!("no comment {id}")))
}

fn nullable(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Null)
}

fn said(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

fn undefined(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| eo_js::undefined_value())
}

/// One recorded call, made through the Rust.
fn call(deps: Deps<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let store = deps.store;
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let index = |at: usize| a(at).as_f64().unwrap_or(f64::NAN);
    // The conversation's thread, read before the call where the flag at `at` is set.
    let thread = |at: usize| -> Outcome<Option<ConversationThread<'_>>> {
        if a(at) == &Value::Bool(true) {
            Ok(Some(conversation_thread::thread_of(store, &t(0), None)?))
        } else {
            Ok(None)
        }
    };
    match function {
        "postAssistReply" => {
            assist_reply::post_assist_reply(deps, &item(store, &t(0))?, &t(1), &t(2), a(3))
        }
        "assistModuleChangeFor" => {
            assist_drafts::assist_module_change_for(deps, &item(store, &t(0))?, &t(1)).map(nullable)
        }
        "isAssistModuleChangeCard" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_drafts::is_assist_module_change_card(deps, &conversation, &said, thread.as_ref())
                .map(Value::Bool)
        }
        "assistModuleChangeCard" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_drafts::assist_module_change_card(deps, &conversation, &said, thread.as_ref())
                .map(nullable)
        }
        "applyAssistModuleChange" => {
            assist_drafts::apply_assist_module_change(deps, &item(store, &t(0))?, &t(1))
        }
        "isAssistDraftCard" => {
            item(store, &t(0))?;
            let thread = thread(2)?;
            assist_drafts::is_assist_draft_card(deps, &t(0), &t(1), thread.as_ref())
                .map(Value::Bool)
        }
        "assistDraftSlot" => {
            item(store, &t(0))?;
            let said = comment(store, &t(1))?;
            let thread = thread(2)?;
            assist_drafts::assist_draft_slot(deps, &t(0), &said, thread.as_ref()).map(nullable)
        }
        "readAssistDraft" => assist_drafts::read_assist_draft(deps, &item(store, &t(0))?, &t(1)),
        "assistDraftForPublish" => {
            assist_drafts::assist_draft_for_publish(deps, &item(store, &t(0))?, &t(1))
        }
        "assistTurnDraftAsPosted" => {
            let conversation = item(store, &t(0))?;
            let output = assist_output::assist_output(a(2))
                .ok_or_else(|| Thrown("the output does not parse".into()))?;
            assist_drafts::assist_turn_draft_as_posted(deps, &conversation, &t(1), &output)
                .map(nullable)
        }
        "modulesWaitingReason" => Ok(json!(assist_drafts::modules_waiting_reason(
            a(0).as_array().map(Vec::as_slice).unwrap_or_default()
        ))),
        "assistModuleCardSlug" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_drafts::assist_module_card_slug(deps, &conversation, &said, thread.as_ref())
                .map(nullable)
        }
        "assistModuleCardReplaced" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_drafts::assist_module_card_replaced(deps, &conversation, &said, thread.as_ref())
                .map(|replaced| replaced.map_or(Value::Null, |replaced| json!(replaced)))
        }
        "assistCardsOf" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_cards::assist_cards_of(deps, &conversation, &said, thread.as_ref())
                .map(|drawn| assist_cards::reply_cards(&drawn))
        }
        "assistCardOf" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(3)?;
            assist_cards::assist_card_of(deps, &conversation, &said, index(2), thread.as_ref())
                .map(nullable)
        }
        "cardOutcome" => {
            let conversation = item(store, &t(0))?;
            let thread = thread(3)?;
            assist_cards::card_outcome(deps, &conversation, &t(1), index(2), thread.as_ref())
        }
        "assistCardView" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            let thread = thread(2)?;
            assist_cards::assist_card_view(deps, &conversation, &said, thread.as_ref())
                .map(nullable)
        }
        "fileCardOutcome" => {
            let (conversation, said) = (item(store, &t(0))?, comment(store, &t(1))?);
            undefined(assist_cards::file_card_outcome(
                deps,
                &conversation,
                &said,
                index(2),
                a(3),
            ))
        }
        "assistCardRefusal" => {
            assist_cards::assist_card_refusal(deps, &item(store, &t(0))?, a(1)).map(said)
        }
        "assistCardBody" => assist_cards::assist_card_body(deps, a(0))
            .map(|body| body.map_or_else(eo_js::undefined_value, Value::String)),
        "postAssistCards" => undefined(assist_cards::post_assist_cards(
            deps,
            &item(store, &t(0))?,
            &t(1),
            &t(2),
            Some(a(3)),
            a(4).as_array().map(Vec::as_slice).unwrap_or_default(),
        )),
        other => panic!("the assistant's reply has no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 21] = [
    "postAssistReply",
    "assistModuleChangeFor",
    "isAssistModuleChangeCard",
    "assistModuleChangeCard",
    "applyAssistModuleChange",
    "isAssistDraftCard",
    "assistDraftSlot",
    "readAssistDraft",
    "assistDraftForPublish",
    "assistTurnDraftAsPosted",
    "modulesWaitingReason",
    "assistModuleCardSlug",
    "assistModuleCardReplaced",
    "assistCardsOf",
    "assistCardOf",
    "cardOutcome",
    "assistCardView",
    "fileCardOutcome",
    "assistCardRefusal",
    "assistCardBody",
    "postAssistCards",
];

#[test]
fn an_assistant_turn_s_reply_and_cards_do_what_the_typescript_roles_do() {
    replay(None);
}

#[test]
fn an_assistant_turn_s_reply_does_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-roles-assist-reply.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-roles-assist-reply.json");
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
    let mut calls_made = 0;
    let mut questions_asked = 0;
    let mut called = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let (store, writer, clock, pushed, recorder) = store_for(&case["tables"]);
        let case_parity = parity.map(|parity| parity.case(case));
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let asked = recorded_call["asked"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            questions_asked += asked.len();
            let table = Table::new(asked);
            let checked = case_parity
                .as_ref()
                .map(|case_parity| case_parity.checked(&store, &table));
            let unported: &dyn eo_shell::core::unported::Unported = match &checked {
                Some(checked) => checked,
                None => &table,
            };
            let answer = call(Deps::new(&store, unported), function, &args);
            let fired = recorder.take();
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            mine.insert(
                "fired".into(),
                Value::Array(fired.iter().map(Fired::recorded).collect()),
            );
            mine.insert(
                "effects".into(),
                Value::Array(
                    fired
                        .iter()
                        .filter_map(Fired::announcement)
                        .map(|announcement| announcement.to_effect())
                        .collect(),
                ),
            );
            mine.insert(
                "pushes".into(),
                Value::Array(std::mem::take(&mut *pushed.0.lock().expect("pushes"))),
            );
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in [
                "returned",
                "undefined",
                "threw",
                "fired",
                "effects",
                "pushes",
            ] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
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
    assert!(calls_made > 150, "a recording of {calls_made} calls");
    assert!(
        questions_asked > 150,
        "a recording of {questions_asked} questions"
    );
}
