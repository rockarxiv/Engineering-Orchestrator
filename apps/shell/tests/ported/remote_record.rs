//! W7d S12a (rust/W7D.md): the remote record, its HTTP client and the drain
//! (rust/eo-core/src/core/record/{remote_record,drain}.rs) against what the TypeScript's
//! `record/remoteRecord.ts`, `managed/serverClient.ts` and `record/drain.ts` do, recorded function
//! by function by `apps/desktop/src/main/shell/ported.remoteRecord.test.ts`.
//!
//! HTTP is a table. Each call's recorded exchanges are served, in order, by a loopback server on a
//! port of its own (the recording's `http://127.0.0.1:4555` is that port here): the reply's status
//! and body as recorded, a connection dropped for a socket that failed, and for a record that
//! never answers, nothing at all — tokio's clock is paused once the request has arrived, so the
//! client's own fifteen-second timeout is what ends it, as the TypeScript's fake timers ended
//! theirs. Every request the reqwest client sends must be the one `fetch` was handed: its method,
//! URL, `content-type` and `authorization` (or none), and its body byte for byte.
//!
//! As the other per-function replays: each call is made on the case's rows with the clock stopped
//! where the recording stopped it, the questions it asks of functions not ported yet — and the
//! callbacks it calls, which the recording writes down in the same list — answered from the
//! recording's table. It must return or throw what the TypeScript did, ask the same questions in
//! the same order, push what it pushed, announce what the store's writes announced, and leave the
//! rows the store writes as the TypeScript left them. Ids either side minted are renamed by order
//! of first appearance.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use eo_shell::core::record::drain::{self, AttachmentStore, DrainOptions};
use eo_shell::core::record::local_record::LocalRecord;
use eo_shell::core::record::remote_record::{
    LocalFuture, RecordTransport, RemoteRecord, RemoteRecordOptions, ServerClient,
    ServerClientOptions,
};
use eo_shell::core::store::{Fired, Outcome, Thrown};
use eo_shell::core::unported::{Deps, Table, Unported, is_undefined};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::common;
use super::memory::{answered, minted, questions, store_for, strings};

/// The recording's address, which a replay's server stands in for.
const RECORDED: &str = "http://127.0.0.1:4555";

/// One request as the loopback server received it.
#[derive(Debug, Clone)]
struct Received {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

/// What the server answers with next, and what it has received.
#[derive(Default)]
struct Served {
    replies: VecDeque<Value>,
    received: Vec<Received>,
    /// Whether a record that never answers paused tokio's clock.
    paused: bool,
}

/// Reads one HTTP/1.1 request: its head, then as much body as `content-length` says.
async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<Received> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    let head_end = loop {
        if let Some(at) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let path = request_line.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = bytes[head_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Some(Received {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// The loopback record: each connection is one exchange, answered from the table.
async fn serve(listener: tokio::net::TcpListener, served: Arc<Mutex<Served>>) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let served = Arc::clone(&served);
        tokio::spawn(async move {
            let Some(received) = read_request(&mut stream).await else {
                return;
            };
            let reply = {
                let mut held = served.lock().expect("the table");
                held.received.push(received);
                held.replies.pop_front()
            };
            let Some(reply) = reply else {
                return;
            };
            if reply.get("fails").is_some() {
                // A socket that failed: closed without an answer.
                drop(stream);
                return;
            }
            if reply.get("hangs").is_some() {
                // A record that never answers: the client's own timeout ends it, on a clock that
                // stops now that the request is here.
                tokio::time::pause();
                served.lock().expect("the table").paused = true;
                let mut rest = [0_u8; 64];
                while matches!(stream.read(&mut rest).await, Ok(read) if read > 0) {}
                return;
            }
            let status = reply["status"].as_u64().expect("a status");
            let text = reply["text"].as_str().expect("a body");
            let head = format!(
                "HTTP/1.1 {status} Answered\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                text.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(text.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
    }
}

/// A JSON value with one string replaced inside every string it holds.
fn swapped(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swapped(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swapped(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn arg(args: &[Value], index: usize) -> Value {
    args.get(index).cloned().unwrap_or(Value::Null)
}

/// A callback the recording wrote down as a question: asked of the table.
fn callback(table: &Rc<Table>, name: &'static str) -> Rc<dyn Fn()> {
    let table = Rc::clone(table);
    Rc::new(move || {
        let _ = table.call(name, Vec::new());
    })
}

/// The attachment store the recording handed the drain, its answers the table's.
struct Files(Rc<Table>);

impl AttachmentStore for Files {
    fn store_imported<'a>(
        &'a self,
        name: &'a Value,
        mime_type: &'a Value,
        data: Vec<u8>,
    ) -> LocalFuture<'a, Outcome<Value>> {
        let mut input = Map::new();
        input.insert("name".into(), name.clone());
        if !is_undefined(mime_type) {
            input.insert("mimeType".into(), mime_type.clone());
        }
        input.insert(
            "dataBase64".into(),
            json!(base64::engine::general_purpose::STANDARD.encode(data)),
        );
        let answer = self
            .0
            .call("attachments.storeImported", vec![Value::Object(input)]);
        Box::pin(async move { answer })
    }

    fn read<'a>(&'a self, path: &'a Value) -> LocalFuture<'a, Outcome<Option<Vec<u8>>>> {
        let answer = self.0.call("attachments.read", vec![path.clone()]);
        Box::pin(async move {
            let held = answer?;
            Ok(held.get("base64").and_then(Value::as_str).map(|text| {
                base64::engine::general_purpose::STANDARD
                    .decode(text)
                    .unwrap_or_default()
            }))
        })
    }

    fn remove_managed<'a>(&'a self, attachment: &'a Value) -> Option<LocalFuture<'a, Outcome<()>>> {
        let answer = self.0.call(
            "attachments.removeManaged",
            vec![json!({ "managed": attachment["managed"], "path": attachment["path"] })],
        );
        Some(Box::pin(async move { answer.map(|_| ()) }))
    }
}

/// What a call of the recording does, through the Rust.
struct Call<'a> {
    deps: Deps<'a>,
    table: &'a Rc<Table>,
    remote: &'a RemoteRecord,
    local: &'a LocalRecord,
    address: &'a str,
}

fn json_of(answer: Outcome<Vec<Value>>) -> Outcome<Value> {
    answer.map(Value::Array)
}

fn nothing(answer: Outcome<()>) -> Outcome<Value> {
    answer.map(|()| eo_js::undefined_value())
}

async fn call(at: Call<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let (deps, remote) = (at.deps, at.remote);
    let a = |index: usize| arg(args, index);
    match function {
        "request" => {
            let config = a(0);
            let client = ServerClient::new(ServerClientOptions {
                address: config["address"].as_str().unwrap_or_default().to_owned(),
                token: config["token"].as_str().map(str::to_owned),
                on_signed_out: Some(callback(at.table, "onSignedOut")),
                timeout_ms: None,
            })
            .map_err(Thrown)?;
            Ok(client
                .request(a(1).as_str().unwrap_or_default(), &a(2))
                .await)
        }
        "ask" => remote
            .ask(deps, a(0).as_str().unwrap_or_default(), a(1))
            .await
            .map(|answer| answer.to_json()),
        "linked" => Ok(Value::Bool(remote.linked())),
        "sessionAsk" => match remote.session() {
            None => Ok(Value::Null),
            Some(session) => session
                .ask(deps, a(0).as_str().unwrap_or_default(), a(1))
                .await
                .map(|answer| answer.to_json()),
        },
        "offerWork" => json_of(remote.offer_work(deps, &a(0)).await),
        "personSpendToday" => remote.person_spend_today(deps, &a(0), &a(1)).await,
        "renewClaims" => {
            let ids = a(1).as_array().cloned().unwrap_or_default();
            json_of(remote.renew_claims(deps, &a(0), &ids).await)
        }
        "releaseLease" => nothing(remote.release_lease(deps, &a(0)).await),
        "releaseLeasesOf" => {
            let held = args.get(1).and_then(Value::as_array).cloned();
            json_of(remote.release_leases_of(deps, &a(0), held.as_deref()).await)
        }
        "createItemFromModule" => remote.create_item_from_module(deps, &a(0)).await,
        "changeDependencies" => remote.change_dependencies(deps, &a(0)).await,
        "updateItemType" => remote.update_item_type(deps, &a(0)).await,
        "sendMessage" => remote.send_message(deps, &a(0)).await,
        "handleMessage" => remote.handle_message(deps, &a(0)).await,
        "updateConflict" => remote.update_conflict(deps, &a(0)).await,
        "templateStatus" => remote.template_status(deps, &a(0)).await,
        "resolveUpdateConflict" => remote.resolve_update_conflict(deps, &a(0)).await,
        "updateConflictChat" => remote.update_conflict_chat(deps, &a(0)).await,
        "writeMemory" => remote.write_memory(deps, &a(0)).await,
        "memoryConsolidations" => remote.memory_consolidations(deps, &a(0)).await,
        "restoreSkillVersion" => remote.restore_skill_version(deps, &a(0)).await,
        "restoreMemoryConsolidation" => remote.restore_memory_consolidation(deps, &a(0)).await,
        "applyTransition" => remote.apply_transition(deps, &a(0)),
        "appendRunEvent" => nothing(remote.append_run_event(
            deps,
            a(0).as_str().unwrap_or_default(),
            a(1).as_str().unwrap_or_default(),
            &a(2),
        )),
        "postComment" => remote.post_comment(deps, &a(0)),
        "mirrorRecordComment" => drain::mirror_record_comment(deps, at.local, &a(0)),
        "drainToRecord" => {
            let config = a(0);
            let flag = |key: &str| config.get(key) == Some(&Value::Bool(true));
            let files = Files(Rc::clone(at.table));
            let change_table = Rc::clone(at.table);
            let on_change = move || {
                let _ = change_table.call("onChange", Vec::new());
            };
            let events_table = Rc::clone(at.table);
            let on_run_events = move |run_id: &str| {
                let _ = events_table.call("onRunEvents", vec![json!(run_id)]);
            };
            let options = DrainOptions {
                record: remote,
                local: at.local,
                device_id: "device-laptop",
                batch_size: config.get("batchSize").and_then(Value::as_i64),
                pull_page_size: config.get("pullPageSize").and_then(Value::as_i64),
                attachments: flag("attachments").then_some(&files as &dyn AttachmentStore),
                on_change: flag("onChange").then_some(&on_change as &dyn Fn()),
                on_run_events: flag("onRunEvents").then_some(&on_run_events as &dyn Fn(&str)),
                queue_only: flag("queueOnly"),
            };
            drain::drain_to_record(deps, &options)
                .await
                .map(|result| result.to_json())
        }
        other => panic!(
            "the remote record has no function {other} (at {})",
            at.address
        ),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 27] = [
    "request",
    "ask",
    "linked",
    "sessionAsk",
    "offerWork",
    "personSpendToday",
    "renewClaims",
    "releaseLease",
    "releaseLeasesOf",
    "createItemFromModule",
    "changeDependencies",
    "updateItemType",
    "sendMessage",
    "handleMessage",
    "updateConflict",
    "templateStatus",
    "resolveUpdateConflict",
    "updateConflictChat",
    "writeMemory",
    "memoryConsolidations",
    "restoreSkillVersion",
    "restoreMemoryConsolidation",
    "applyTransition",
    "appendRunEvent",
    "postComment",
    "mirrorRecordComment",
    "drainToRecord",
];

/// A request as the server received it, in the recording's terms.
fn as_recorded(received: &Received, address: &str) -> Value {
    let mut headers = Map::new();
    for name in ["content-type", "authorization"] {
        if let Some((_, value)) = received.headers.iter().find(|(held, _)| held == name) {
            headers.insert(name.into(), json!(value));
        }
    }
    json!({
        "method": received.method,
        "url": format!("{address}{}", received.path).replace(address, RECORDED),
        "headers": headers,
        "body": received.body.replace(address, RECORDED),
    })
}

#[test]
fn the_remote_record_and_the_drain_do_what_the_typescript_does() {
    let recorded = common::fixture("ported-remote-record.json");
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
    let written: Vec<String> = recorded["written"]
        .as_array()
        .expect("written")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut exchanges = 0;
    let mut called = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(replay_case(
            case,
            &written,
            &mut calls_made,
            &mut exchanges,
            &mut called,
        ));
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 100, "a recording of {calls_made} calls");
    assert!(exchanges > 100, "a recording of {exchanges} exchanges");
}

async fn replay_case(
    case: &Value,
    written: &[String],
    calls_made: &mut usize,
    exchanges: &mut usize,
    called: &mut BTreeSet<String>,
) {
    let what = case["what"].as_str().unwrap_or_default();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a loopback port");
    let address = format!(
        "http://127.0.0.1:{}",
        listener.local_addr().expect("its address").port()
    );
    let served = Arc::new(Mutex::new(Served::default()));
    let server = tokio::spawn(serve(listener, Arc::clone(&served)));
    let (store, writer, clock, pushed, recorder) = store_for(&case["tables"]);
    let local = Rc::new(LocalRecord::default());
    let mut known = HashSet::new();
    strings(&case["tables"], &mut known);
    let mut ours = Vec::new();
    let mut theirs = Vec::new();
    // One client for the case, as a device holds one; its callback asks the current call's table.
    let current = Rc::new(RefCell::new(Rc::new(Table::new(&[]))));
    let signed_out_table = Rc::clone(&current);
    let client: Option<Rc<dyn RecordTransport>> =
        case["signedIn"].as_bool().unwrap_or(true).then(|| {
            Rc::new(
                ServerClient::new(ServerClientOptions {
                    address: address.clone(),
                    token: Some("device-token-1".into()),
                    on_signed_out: Some(Rc::new(move || {
                        let _ = signed_out_table.borrow().call("onSignedOut", Vec::new());
                    })),
                    timeout_ms: None,
                })
                .expect("a client"),
            ) as Rc<dyn RecordTransport>
        });
    for recorded_call in case["calls"].as_array().expect("calls") {
        strings(&recorded_call["args"], &mut known);
        let function = recorded_call["fn"].as_str().expect("fn");
        called.insert(function.to_owned());
        clock.set(recorded_call["now"].as_i64().expect("now"));
        let args: Vec<Value> = recorded_call["args"]
            .as_array()
            .map(|args| {
                args.iter()
                    .map(|one| swapped(one, RECORDED, &address))
                    .collect()
            })
            .unwrap_or_default();
        {
            let mut held = served.lock().expect("the table");
            held.received.clear();
            held.replies = recorded_call["http"]
                .as_array()
                .map(|http| http.iter().map(|one| one["response"].clone()).collect())
                .unwrap_or_default();
        }
        let table = Rc::new(Table::new(
            recorded_call["asked"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        ));
        *current.borrow_mut() = Rc::clone(&table);
        let client = client.clone();
        let remote = RemoteRecord::new(RemoteRecordOptions {
            local: Rc::clone(&local),
            transport: Rc::new(move || client.clone()),
            device_id: "device-laptop".into(),
            on_sync_change: Some(callback(&table, "onSyncChange")),
        });
        let unported: &dyn Unported = &*table;
        let answer = call(
            Call {
                deps: Deps::new(&store, unported),
                table: &table,
                remote: &remote,
                local: &local,
                address: &address,
            },
            function,
            &args,
        )
        .await;
        // A record that never answered paused the clock; the next call runs on real time again.
        if std::mem::take(&mut served.lock().expect("the table").paused) {
            tokio::time::resume();
        }
        let mut mine = Map::new();
        answered(&mut mine, answer);
        // As the recorder's `JSON.stringify` wrote them: an `undefined` argument is `null` there.
        let asked = table
            .asked()
            .into_iter()
            .map(|mut question| {
                if let Some(args) = question.get_mut("args").and_then(Value::as_array_mut) {
                    for arg in args
                        .iter_mut()
                        .filter(|arg| **arg == eo_js::undefined_value())
                    {
                        *arg = Value::Null;
                    }
                }
                question
            })
            .collect();
        mine.insert("asked".into(), Value::Array(asked));
        mine.insert(
            "fired".into(),
            Value::Array(recorder.take().iter().map(Fired::recorded).collect()),
        );
        let pushes: Vec<Value> = std::mem::take(&mut *pushed.0.lock().expect("pushes"));
        mine.insert("pushes".into(), Value::Array(pushes));
        let received: Vec<Value> = served
            .lock()
            .expect("the table")
            .received
            .iter()
            .map(|one| as_recorded(one, &address))
            .collect();
        *exchanges += received.len();
        mine.insert("http".into(), Value::Array(received));
        ours.push(swapped(&Value::Object(mine), &address, RECORDED));
        let mut recorded_out = Map::new();
        for key in ["returned", "undefined", "threw", "fired", "pushes"] {
            if let Some(value) = recorded_call.get(key) {
                recorded_out.insert(key.into(), value.clone());
            }
        }
        recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
        recorded_out.insert(
            "http".into(),
            Value::Array(
                recorded_call["http"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|one| one["request"].clone())
                    .collect(),
            ),
        );
        theirs.push(Value::Object(recorded_out));
        *calls_made += 1;
    }
    server.abort();
    let after = writer
        .read(|connection| Ok(common::snapshot(connection, written)))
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
        for key in [
            "returned",
            "undefined",
            "threw",
            "asked",
            "fired",
            "pushes",
            "http",
        ] {
            assert_eq!(
                mine.get(key),
                recorded_call.get(key),
                "{what}, call {index} ({}): {key}",
                case["calls"][index]["fn"]
            );
        }
    }
    for table in written {
        assert_eq!(
            ours["after"][table], theirs["after"][table],
            "{what}: the rows of {table}"
        );
    }
}
