//! The rest of a conversation's proposals, and the assistant's item-type and job cards
//! (rust/eo-core/src/core/roles/discussion_proposals.rs, discussion_cards.rs, item_type_commands.rs,
//! item_type_cards.rs, job_cards.rs; rust/CORE.md W7c) against what `roles/discussion.ts`,
//! `roles/itemTypeCards.ts` (with `ipc/itemTypeCommands.ts`'s judgements) and `roles/jobCards.ts`
//! (with `jobs/placement.ts`'s `runsOnOf`) do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.rolesDiscussion.test.ts`.
//!
//! Replayed as `roles_build.rs` replays the scenario chat: each case's rows loaded into a database
//! built from the backend's own migrations; each call made through the Rust on the Rust store with
//! the clock stopped where the recording stopped it, the questions it asks of what is not ported
//! here (`applyDiscussionProposal`'s transaction, and the developer pack's `reachedGateWarning`)
//! answered from the recording's table; and held to what the TypeScript returned or threw, asked,
//! announced and pushed, and to every table the TypeScript left. A conversation, an item type or
//! a job named by id is read first, as the recording's harness reads it; the items a case says the organisation's
//! record holds are the store's replicas. Ids either side minted are renamed by order of first
//! appearance.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use eo_shell::core::roles::{
    discussion_cards, discussion_proposals, item_type_cards, item_type_commands, job_cards, reads,
    scenario,
};
use eo_shell::core::store::{Fired, Outcome, Store, Thrown};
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

/// The conversation a call names, read by id as `getItem` reads it (or the harness's throw).
fn item(store: &Store, given: &Value) -> Outcome<Value> {
    let id = given.as_str().unwrap_or_default();
    reads::get_item(store, id)?.ok_or_else(|| Thrown(format!("no item {id}")))
}

/// The item type a call names, read by id as `getItemType` reads it.
fn item_type(store: &Store, given: &Value) -> Outcome<Value> {
    let id = given.as_str().unwrap_or_default();
    item_type_commands::get_item_type(store, id)?
        .ok_or_else(|| Thrown(format!("no item type {id}")))
}

/// `null` for none, else the string.
fn nullable(found: Option<String>) -> Value {
    found.map_or(Value::Null, Value::String)
}

/// One recorded call, made through the Rust.
fn call(deps: Deps<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let store = deps.store;
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let warn = |item: &Value, dependency: &Value, step: &str| -> Outcome<Option<String>> {
        let answer = deps.ask(
            "reachedGateWarning",
            vec![item["key"].clone(), dependency["key"].clone(), json!(step)],
        )?;
        Ok(answer.as_str().map(str::to_owned))
    };
    match function {
        "proposalOfComment" => {
            discussion_proposals::proposal_of_comment(store, &item(store, a(0))?, &t(1), None)
                .map(|found| found.unwrap_or_else(eo_js::undefined_value))
        }
        "applyDiscussionProposal" => discussion_proposals::apply_discussion_proposal(
            deps,
            &warn,
            &item(store, a(0))?,
            &t(1),
            a(2).as_str(),
            Some(a(3)).filter(|chosen| !chosen.is_null()),
            a(4).as_array().map(Vec::as_slice).unwrap_or_default(),
        ),
        "reorderOnTheRecord" => {
            discussion_proposals::reorder_on_the_record(store, &item(store, a(0))?, &t(1))
                .map(|found| found.unwrap_or(Value::Null))
        }
        "handedOver" => Ok(discussion_proposals::handed_over(a(0))),
        "renderProposal" => discussion_cards::render_proposal(store, &item(store, a(0))?, a(1)),
        "summariseProposal" => {
            discussion_cards::summarise_proposal(store, &item(store, a(0))?, a(1))
        }
        "describeProposal" => discussion_cards::describe_proposal(store, &item(store, a(0))?, a(1)),
        "postDiscussionQuestions" => scenario::post_discussion_questions(
            store,
            &item(store, a(0))?,
            &t(1),
            &t(2),
            a(3).as_array().map(Vec::as_slice).unwrap_or_default(),
        )
        .map(|()| eo_js::undefined_value()),
        "isItemTypeCard" => Ok(Value::Bool(item_type_cards::is_item_type_card(a(0)))),
        "itemTypeShape" => item_type_cards::item_type_shape(&item_type(store, a(0))?),
        "itemTypeUpdatePayload" => {
            item_type_cards::item_type_update_payload(&item_type(store, a(0))?, a(1))
        }
        "itemTypeCardRefusal" => item_type_cards::item_type_card_refusal(store, a(0)).map(nullable),
        "itemTypeCardDetail" => item_type_cards::item_type_card_detail(store, a(0)),
        "itemTypeCardBody" => item_type_cards::item_type_card_body(store, a(0)).map(Value::String),
        "createItemTypeProblem" => {
            item_type_commands::create_item_type_problem(store, a(0), a(1)).map(nullable)
        }
        "updateItemTypeProblem" => {
            item_type_commands::update_item_type_problem(store, &item_type(store, a(0))?, a(1))
                .map(nullable)
        }
        "deleteItemTypeProblem" => {
            item_type_commands::delete_item_type_problem(store, &item_type(store, a(0))?)
        }
        "fieldsAsWritten" => {
            let existing = match a(0) {
                Value::Null => None,
                given => Some(item_type(store, given)?),
            };
            item_type_commands::fields_as_written(existing.as_ref(), a(1)).map(Value::Array)
        }
        "isJobCard" => Ok(Value::Bool(job_cards::is_job_card(a(0)))),
        "keptJob" => job_cards::kept_job(store, &t(0)).map(|job| job.unwrap_or(Value::Null)),
        "runsOnOf" => Ok(job_cards::runs_on_of(a(0))),
        "triggerOfCard" => Ok(job_cards::trigger_of_card(
            a(0),
            Some(a(1)).filter(|standing| !standing.is_null()),
        )),
        "jobUpdatePayload" => {
            let job = job_cards::get_job(store, &t(0))?
                .ok_or_else(|| Thrown(format!("no job {}", t(0))))?;
            job_cards::job_update_payload(&job, a(1))
                .map(|payload| payload.unwrap_or_else(Value::String))
        }
        "jobCardRefusal" => job_cards::job_card_refusal(store, a(0)).map(nullable),
        "jobCardDetail" => {
            job_cards::job_card_detail(store, a(0), Some(a(1)).filter(|outcome| !outcome.is_null()))
        }
        "jobCardBody" => job_cards::job_card_body(store, a(0)).map(Value::String),
        "createdJobSaid" => Ok(Value::String(job_cards::created_job_said(
            a(0),
            Some(a(1)).filter(|notice| !notice.is_null()),
        ))),
        "filedItemSaid" => Ok(Value::String(job_cards::filed_item_said(a(0)))),
        other => panic!("discussion.ts has no function {other} here"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 28] = [
    "proposalOfComment",
    "applyDiscussionProposal",
    "reorderOnTheRecord",
    "handedOver",
    "renderProposal",
    "summariseProposal",
    "describeProposal",
    "postDiscussionQuestions",
    "isItemTypeCard",
    "itemTypeShape",
    "itemTypeUpdatePayload",
    "itemTypeCardRefusal",
    "itemTypeCardDetail",
    "itemTypeCardBody",
    "createItemTypeProblem",
    "updateItemTypeProblem",
    "deleteItemTypeProblem",
    "fieldsAsWritten",
    "isJobCard",
    "keptJob",
    "runsOnOf",
    "triggerOfCard",
    "jobUpdatePayload",
    "jobCardRefusal",
    "jobCardDetail",
    "jobCardBody",
    "createdJobSaid",
    "filedItemSaid",
];

#[test]
fn a_conversations_proposals_do_what_the_typescript_discussion_does() {
    replay(None);
}

#[test]
fn a_conversations_proposals_do_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-roles-discussion.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-roles-discussion.json");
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
        let replicas: Vec<String> = case["replicaItems"]
            .as_array()
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let store = store.with_replicas(Rc::new(move |item_id| {
            item_id.is_some_and(|id| replicas.iter().any(|replica| replica == id))
        }));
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
    assert!(calls_made > 100, "a recording of {calls_made} calls");
    assert!(
        questions_asked > 40,
        "a recording of {questions_asked} questions"
    );
}
