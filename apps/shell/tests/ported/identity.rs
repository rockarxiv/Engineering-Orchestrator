//! W8 C1 (rust/W8.md): identity, session and policy (rust/eo-core/src/core/channels/identity)
//! against what the TypeScript handlers do, recorded channel by channel by
//! `apps/desktop/src/main/shell/ported.identity.test.ts` against a real headless record server.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations, and each
//! call is answered through the Rust handlers with the clock stopped where the recording stopped
//! it. What was random there is the recording's here: the secrets the desktop minted, the salts
//! it hashed a password over, and what the machine calls itself. HTTP is a table: each call's
//! recorded exchanges are served, in order, by a loopback server on a port of its own (the
//! recording's `http://127.0.0.1:4555` is that port here), and every request the Rust sends must
//! be the one `fetch` was handed — its method, URL, `content-type` and `authorization`, and its
//! body. Each call must answer what the TypeScript answered, push what it pushed, and leave the
//! files under `managed/` and `organisation-secrets/` as they were left; each case, every table
//! as the TypeScript left it. Ids either side minted are renamed by order of first appearance;
//! a payload naming an id an earlier answer minted is handed the replay's own.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use eo_shell::core::ManualClock;
use eo_shell::core::channels::identity::{self, Identity};
use eo_shell::core::providers::secrets::SecretStore;
use eo_shell::core::record::session::SessionStore;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::common;
use super::core_channels::{Pushed, minted, strings};

/// The recording's address, which a replay's server stands in for.
const RECORDED: &str = "http://127.0.0.1:4555";

/// A keychain that keeps what it is handed as it is, and says it is a real one: the recording's.
struct Passthrough;

impl SecretStore for Passthrough {
    fn is_encryption_available(&self) -> bool {
        true
    }

    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, String> {
        Ok(plain.as_bytes().to_vec())
    }

    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(encrypted).into_owned())
    }

    fn selected_storage_backend(&self) -> Option<String> {
        Some("gnome_libsecret".into())
    }
}

/// One request as the loopback server received it.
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

/// `value` with each string's `from` replaced by `to`.
fn swapped(value: &Value, swaps: &[(String, String)]) -> Value {
    match value {
        Value::String(text) => Value::String(
            swaps
                .iter()
                .fold(text.clone(), |text, (from, to)| text.replace(from, to)),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swapped(item, swaps)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swapped(item, swaps)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The files a sign-in and the organisation's secrets keep, by path under the data directory.
fn files(data: &Path) -> Value {
    let mut kept = Map::new();
    for directory in ["managed", "organisation-secrets"] {
        let Ok(entries) = std::fs::read_dir(data.join(directory)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let bytes = std::fs::read(data.join(directory).join(&name)).expect("a kept file");
            kept.insert(
                format!("{directory}/{name}"),
                json!(String::from_utf8_lossy(&bytes)),
            );
        }
    }
    Value::Object(kept)
}

/// A data directory of the case's own.
fn data_directory() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "eo-ported-identity-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("a data directory");
    path
}

/// What the recording holds one call to.
fn recorded(call: &Value) -> Value {
    json!({
        "payload": call.get("payload").cloned().unwrap_or(Value::Null),
        "result": call["result"],
        "pushes": call["pushes"],
        "http": call["http"]
            .as_array()
            .map(|http| http.iter().map(|one| one["request"].clone()).collect::<Vec<_>>())
            .unwrap_or_default(),
        "files": call["files"],
    })
}

/// A queue of the recording's values, handed out in order.
fn queue_of(values: &Value) -> VecDeque<String> {
    values
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_identity_session_and_policy_channels_answer_write_push_and_ask_the_record_as_the_typescript_does()
 {
    let recording = common::fixture("ported-identity.json");
    let named: BTreeSet<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        named,
        identity::CHANNELS.into_iter().collect(),
        "the recording and the port name the same channels"
    );
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let machine = recording["machine"].as_str().expect("machine").to_owned();
    let mut seen = BTreeSet::new();
    let mut calls_made = 0;
    let mut exchanges = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(replay_case(
            case,
            &recording["constants"],
            &tables,
            &machine,
            &mut seen,
            &mut calls_made,
            &mut exchanges,
        ));
    }
    assert_eq!(
        seen.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        identity::CHANNELS.into_iter().collect(),
        "every channel this slice ports is recorded, and only those"
    );
    assert!(calls_made > 90, "a recording of {calls_made} calls");
    assert!(exchanges > 20, "a recording of {exchanges} exchanges");
}

async fn replay_case(
    case: &Value,
    constants: &Value,
    tables: &[String],
    machine: &str,
    seen: &mut BTreeSet<String>,
    calls_made: &mut usize,
    exchanges: &mut usize,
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
    let store = Rc::new(Store::new(
        Arc::clone(&writer),
        Rc::clone(&recorder) as Rc<dyn Announce>,
    ));
    let data = data_directory();
    let session = Rc::new(SessionStore {
        directory: data.join("managed"),
        organisation_secrets: data.join("organisation-secrets"),
        store: Rc::new(Passthrough),
    });
    let mints: Rc<RefCell<VecDeque<String>>> = Rc::default();
    let salts: Rc<RefCell<VecDeque<String>>> = Rc::default();
    let named = machine.to_owned();
    let minting = Rc::clone(&mints);
    let salting = Rc::clone(&salts);
    let handlers = Identity {
        store: Rc::clone(&store),
        session,
        machine_name: Rc::new(move || named.clone()),
        mint: Rc::new(move || {
            minting
                .borrow_mut()
                .pop_front()
                .expect("the Rust minted a secret the TypeScript did not")
        }),
        salt: Rc::new(move || {
            let salt = salting
                .borrow_mut()
                .pop_front()
                .expect("the Rust salted a password the TypeScript did not");
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(salt)
                .expect("a salt")
        }),
    };

    let mut known = HashSet::new();
    strings(&case["tables"], &mut known);
    strings(constants, &mut known);
    let mut our_names: Vec<String> = Vec::new();
    let mut their_names: Vec<String> = Vec::new();
    for (index, call) in case["calls"].as_array().expect("calls").iter().enumerate() {
        let channel = call["channel"].as_str().expect("channel");
        seen.insert(channel.to_owned());
        clock.set(call["now"].as_i64().expect("now"));
        *mints.borrow_mut() = queue_of(&call["minted"]);
        *salts.borrow_mut() = queue_of(&call["salts"]);
        {
            let mut held = served.lock().expect("the table");
            held.received.clear();
            held.replies = call["http"]
                .as_array()
                .map(|http| http.iter().map(|one| one["response"].clone()).collect())
                .unwrap_or_default();
        }
        // The ids an earlier answer minted, as this replay minted them.
        let mut swaps: Vec<(String, String)> = their_names
            .iter()
            .zip(&our_names)
            .filter(|(theirs, ours)| theirs != ours)
            .map(|(theirs, ours)| (theirs.clone(), ours.clone()))
            .collect();
        swaps.push((RECORDED.to_owned(), address.clone()));
        let payload = call.get("payload").map(|payload| swapped(payload, &swaps));
        let result = identity::answer(&handlers, channel, payload.as_ref())
            .unwrap_or_else(|| panic!("{channel} is not answered here"))
            .await;
        let received: Vec<Value> = served
            .lock()
            .expect("the table")
            .received
            .iter()
            .map(|one| as_recorded(one, &address))
            .collect();
        *exchanges += received.len();
        let back = [(address.clone(), RECORDED.to_owned())];
        let ours = swapped(
            &json!({
                "payload": payload.unwrap_or(Value::Null),
                "result": result,
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "http": received,
                "files": files(&data),
            }),
            &back,
        );
        let ours = minted(&ours, &known, &mut our_names);
        let theirs = minted(&recorded(call), &known, &mut their_names);
        assert_eq!(
            ours,
            theirs,
            "{what}, call {index} ({channel} {})",
            call.get("payload")
                .map(Value::to_string)
                .unwrap_or_default()
        );
        *calls_made += 1;
    }
    let after = writer
        .read(|connection| Ok(common::snapshot(connection, tables)))
        .expect("the rows after");
    let ours = minted(&after, &known, &mut our_names);
    let theirs = minted(&case["after"], &known, &mut their_names);
    for table in tables {
        assert_eq!(ours[table], theirs[table], "{what}: the rows of {table}");
    }
    server.abort();
    let _ = std::fs::remove_dir_all(&data);
}
