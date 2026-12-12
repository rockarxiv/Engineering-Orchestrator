//! `eo-store` (rust/eo-core/src/core/store, rust/CORE.md W7a) against what the TypeScript's repo functions do,
//! recorded function by function by `apps/desktop/src/main/shell/ported.store.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations; each
//! call is made through the Rust store with the clock stopped where the recording stopped it,
//! and must return or throw what the TypeScript did, announce what it announced (whole, as the
//! buses' listeners are handed it, and as the link's effect), and push what it pushed; and the
//! case must leave every table exactly as the TypeScript left it, byte for byte in every stored
//! column. Ids either side minted are renamed by order of first appearance, inside strings too.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::store::run_events::RunEventBuffer;
use eo_shell::core::store::{
    Announce, Outcome, Recorder, Store, Thrown, comments, guards, leases, messages, run_events,
    runs, transitions,
};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// What a call answered: a value, `undefined`, or what it threw.
type Answered = Outcome<Option<Value>>;

fn some(value: Outcome<Value>) -> Answered {
    value.map(Some)
}

fn none(done: Outcome<()>) -> Answered {
    done.map(|()| None)
}

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// One recorded call, made through the store.
fn call(
    store: &Store,
    buffer: &mut Option<RunEventBuffer>,
    function: &str,
    args: &[Value],
) -> Answered {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let given = |index: usize| args.get(index);
    match function {
        "transitionItem" => some(transitions::transition_item(store, a(0))),
        "postComment" => some(comments::post_comment(store, a(0))),
        "postOutputComment" => some(comments::post_output_comment(store, a(0))),
        "getComment" => comments::get_comment(store, &t(0)),
        "listMentionsForComment" => some(comments::list_mentions_for_comment(store, &t(0))),
        "listOpenAgentMentions" => some(comments::list_open_agent_mentions(store)),
        "resolveMentions" => none(comments::resolve_mentions(store, &t(0))),
        "settleMention" => none(comments::settle_mention(store, a(0))),
        "askAgentAbout" => some(comments::ask_agent_about(store, &t(0), &t(1)).map(Value::Bool)),
        "dismissOpenMentionsForComment" => {
            none(comments::dismiss_open_mentions_for_comment(store, &t(0)))
        }
        "dismissOpenMentionForAgent" => none(comments::dismiss_open_mention_for_agent(
            store,
            &t(0),
            &t(1),
        )),
        "setCommentPinned" => none(comments::set_comment_pinned(
            store,
            &t(0),
            a(1) == &Value::Bool(true),
            a(2),
        )),
        "createRun" => some(runs::create_run(store, a(0))),
        "getRun" => runs::get_run(store, &t(0)),
        "updateRun" => some(runs::update_run(store, &t(0), a(1))),
        "attributeMirroredRun" => {
            some(runs::attribute_mirrored_run(store, &t(0), &t(1)).map(Value::Bool))
        }
        "activeRunForItem" => runs::active_run_for_item(store, &t(0)),
        "listActiveRuns" => some(runs::list_active_runs(store)),
        "markRunSynced" => none(runs::mark_run_synced(store, &t(0), a(1), a(2))),
        "runSyncBookmark" => runs::run_sync_bookmark(store, &t(0)),
        "appendRunEvent" => none(run_events::append_run_event(store, &t(0), a(1), a(2))),
        "appendRunEventAt" => none(run_events::append_run_event_at(
            store,
            &t(0),
            a(1),
            a(2),
            a(3),
        )),
        "appendSyncedRunEvents" => some(
            run_events::append_synced_run_events(store, &t(0), &t(1), a(2))
                .map(|count| json!(count)),
        ),
        "highestRunEventSeq" => some(run_events::highest_run_event_seq(store, &t(0))),
        "listRunEvents" => some(run_events::list_run_events(store, &t(0))),
        "createRunEventBuffer" => {
            *buffer = Some(RunEventBuffer::new(a(0)));
            Ok(None)
        }
        "buffer.append" => match buffer.as_mut() {
            Some(held) => some(held.append(store, &t(0), a(1), a(2))),
            None => Err(Thrown("no buffer".into())),
        },
        "buffer.flush" => match buffer.as_mut() {
            Some(held) => none(held.flush(store)),
            None => Err(Thrown("no buffer".into())),
        },
        "buffer.tick" => match buffer.as_mut() {
            Some(held) => none(held.tick(store)),
            None => Ok(None),
        },
        "buffer.dispose" => match buffer.take() {
            Some(held) => none(held.dispose(store)),
            None => Err(Thrown("no buffer".into())),
        },
        "grantLease" => some(leases::grant_lease(store, a(0))),
        "renewLease" => some(leases::renew_lease(store, a(0))),
        "releaseLease" => some(leases::release_lease(store, &t(0), &t(1)).map(Value::Bool)),
        "releaseDeviceLeases" => some(leases::release_device_leases(
            store,
            &t(0),
            a(1).as_array().map(Vec::as_slice).unwrap_or_default(),
        )),
        "leaseFor" => some(leases::lease_for(store, &t(0))),
        "listLeases" => some(leases::list_leases(store)),
        "listExpiredLeases" => some(leases::list_expired_leases(store, a(0))),
        "insertMessage" => some(messages::insert_message(
            store,
            a(0),
            given(1),
            given(2).and_then(Value::as_str),
        )),
        "getMessage" => messages::get_message(store, &t(0)),
        "markMessageHandled" => {
            messages::mark_message_handled(store, &t(0), &t(1), given(2), given(3), given(4))
        }
        "reviseOpenMessage" => messages::revise_open_message(store, &t(0), a(1), given(2)),
        "hasMessageAbout" => {
            some(messages::has_message_about(store, &t(0), &t(1)).map(Value::Bool))
        }
        "openMessageAbout" => messages::open_message_about(store, &t(0), &t(1)),
        "markMessagesAboutResolved" => some(messages::mark_messages_about_resolved(
            store,
            &t(0),
            &t(1),
            given(2),
        )),
        "sweepHandledMessages" => {
            some(messages::sweep_handled_messages(store, given(0)).map(|count| json!(count)))
        }
        "sendMessage" => some(messages::send_message(store, a(0), given(1))),
        "sendMessageHere" => some(messages::send_message_here(
            store,
            a(0),
            a(1) == &Value::Bool(true),
            given(2),
        )),
        "sendMessageToAdmins" => some(messages::send_message_to_admins(
            store,
            a(0),
            given(1),
            given(2).and_then(Value::as_str),
        )),
        "resolveMessage" => messages::resolve_message(store, &t(0), given(1)),
        "reviseMessage" => messages::revise_message(store, &t(0), a(1), given(2)),
        "resolveMessagesAbout" => some(
            messages::resolve_messages_about(store, &t(0), &t(1), given(2))
                .map(|count| json!(count)),
        ),
        "readGuards" => some(guards::read_guards(store)),
        other => panic!("the store has no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 52] = [
    "transitionItem",
    "postComment",
    "postOutputComment",
    "getComment",
    "listMentionsForComment",
    "listOpenAgentMentions",
    "resolveMentions",
    "settleMention",
    "askAgentAbout",
    "dismissOpenMentionsForComment",
    "dismissOpenMentionForAgent",
    "setCommentPinned",
    "createRun",
    "getRun",
    "updateRun",
    "attributeMirroredRun",
    "activeRunForItem",
    "listActiveRuns",
    "markRunSynced",
    "runSyncBookmark",
    "appendRunEvent",
    "appendRunEventAt",
    "appendSyncedRunEvents",
    "highestRunEventSeq",
    "listRunEvents",
    "createRunEventBuffer",
    "buffer.append",
    "buffer.flush",
    "buffer.tick",
    "buffer.dispose",
    "grantLease",
    "renewLease",
    "releaseLease",
    "releaseDeviceLeases",
    "leaseFor",
    "listLeases",
    "listExpiredLeases",
    "insertMessage",
    "getMessage",
    "markMessageHandled",
    "reviseOpenMessage",
    "hasMessageAbout",
    "openMessageAbout",
    "markMessagesAboutResolved",
    "sweepHandledMessages",
    "sendMessage",
    "sendMessageHere",
    "sendMessageToAdmins",
    "resolveMessage",
    "reviseMessage",
    "resolveMessagesAbout",
    "readGuards",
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
fn the_store_does_what_the_typescript_repo_functions_do() {
    let recorded = common::fixture("ported-store.json");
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
        let replica = case.get("replica") == Some(&Value::Bool(true));
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        )
        .with_replicas(Rc::new(move |_| replica));
        let mut buffer = None;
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
            let answered = if recorded_call.get("held") == Some(&Value::Bool(true)) {
                store.hold(|| call(&store, &mut buffer, function, &args))
            } else {
                call(&store, &mut buffer, function, &args)
            };
            let pushes = std::mem::take(&mut *pushed.0.lock().expect("pushes"));
            ours.push(outcome(answered, &recorder.take(), pushes));
            theirs.push(recorded_outcome(recorded_call));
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
}
