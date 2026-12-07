//! The MCP servers and connectors the shell answers (rust/eo-core/src/ported/connectors.rs) against what the
//! TypeScript backend answers, pushes, writes and leaves on disk (`ported-connectors.json`,
//! recorded by apps/desktop/src/main/shell/ported.connectors.test.ts).
//!
//! Each case starts from its rows, its files under userData and its keychain; each call is made
//! signed in to an organisation or not, as recorded, which is how the backend answers the
//! shell's `isReplica`. Every call must answer and push as recorded, and the case must leave the
//! same rows (ids minted by a write held to being fresh and used where the TypeScript used them)
//! and the same files.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use eo_shell::link::Keychain;
use eo_shell::ported::connectors;
use eo_shell::ported::secrets::Secrets;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request, Router};
use serde_json::{Value, json};

use super::common;

const ROOTS: [&str; 3] = [
    "module-secrets",
    "organisation-secrets",
    "mcp-server-secrets",
];

/// The pushes a call made, and the backend's answers to the shell's questions: signed in or
/// not, as the call was recorded.
#[derive(Default)]
struct Backend {
    pushes: std::sync::Mutex<Vec<Value>>,
    effects: std::sync::Mutex<Vec<Value>>,
    signed_in: AtomicBool,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Pusher for Backend {
    fn push(&self, channel: &str, payload: Value) {
        self.pushes
            .lock()
            .expect("pushes")
            .push(json!({ "channel": channel, "payload": payload }));
    }

    fn effect(&self, effect: Value) {
        self.effects.lock().expect("effects").push(effect);
    }

    fn ask(&self, question: &str, args: Value) -> Asked {
        self.asked.lock().expect("asked").push(question.to_owned());
        let answer = match question {
            "isReplica" if args == json!({ "itemId": null }) => {
                Ok(Value::Bool(self.signed_in.load(Ordering::SeqCst)))
            }
            other => Err(format!("no answer to {other} {args}")),
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: Request) -> Answer {
        Box::pin(std::future::ready(
            json!({ "handedBackToTheBackend": request.channel }),
        ))
    }
}

fn keychain(recorded: &Value) -> Keychain {
    let key = |name: &str| recorded[name].as_str().map(str::to_owned);
    Keychain {
        scheme: match recorded["scheme"].as_str() {
            Some("darwin") => "darwin",
            Some("win32") => "win32",
            _ => "linux",
        },
        v10: key("v10"),
        v11: key("v11"),
        backend: recorded["backend"].as_str().expect("backend").to_owned(),
        available: recorded["available"].as_bool().expect("available"),
    }
}

fn user_data() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "eo-ported-connectors-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("userData");
    path
}

fn arrange(root: &Path, entries: &Value) {
    for entry in entries.as_array().expect("files") {
        let path = root.join(entry["path"].as_str().expect("path"));
        if entry["dir"] == true {
            std::fs::create_dir_all(&path).expect("a directory");
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("its directory");
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(entry["base64"].as_str().expect("base64"))
            .expect("base64");
        std::fs::write(&path, bytes).expect("a file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = u32::try_from(entry["mode"].as_u64().expect("mode")).expect("a mode");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .expect("its mode");
        }
    }
}

/// Every file and directory under the roots, as the recorder lists them.
fn listed(root: &Path) -> Value {
    fn walk(root: &Path, relative: &str, out: &mut Vec<Value>) {
        let absolute = root.join(relative);
        let metadata = std::fs::symlink_metadata(&absolute).expect("metadata");
        if metadata.is_dir() {
            out.push(json!({ "path": relative, "dir": true }));
            let mut names: Vec<String> = std::fs::read_dir(&absolute)
                .expect("a directory")
                .map(|entry| {
                    entry
                        .expect("an entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            for name in names {
                walk(root, &format!("{relative}/{name}"), out);
            }
        } else {
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt as _;
                metadata.permissions().mode() & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0o600;
            let bytes = std::fs::read(&absolute).expect("a file");
            out.push(json!({
                "path": relative,
                "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
                "mode": mode,
            }));
        }
    }
    let mut out = Vec::new();
    for top in ROOTS {
        if root.join(top).exists() {
            walk(root, top, &mut out);
        }
    }
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Value::Array(out)
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Ids minted during the case, replaced by their order of first appearance.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) if is_uuid(text) && !known.contains(text) => {
            let index = names
                .iter()
                .position(|name| name == text)
                .unwrap_or_else(|| {
                    names.push(text.clone());
                    names.len() - 1
                });
            Value::String(format!("<minted {index}>"))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), minted(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[tokio::test]
async fn the_mcp_servers_and_connectors_answer_write_and_leave_files_as_the_typescript_backend_does()
 {
    let recorded = common::fixture("ported-connectors.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 40, "a recording of {} cases", cases.len());
    let mut seen = std::collections::BTreeSet::new();
    let mut signed_in_calls = 0;
    for case in cases {
        let what = case["what"].as_str().expect("what");
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            eo_shell::ported::store::register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let root = user_data();
        arrange(&root, &case["files"]);
        assert_eq!(listed(&root), case["files"], "{what}: arranged");
        let backend = Arc::new(Backend::default());
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&backend) as Arc<dyn Pusher>,
        ));
        let router = connectors::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
            Arc::new(Secrets {
                keychain: keychain(&case["keychain"]),
                user_data: root.clone(),
            }),
        );
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let signed_in = call.get("signedIn") == Some(&Value::Bool(true));
            signed_in_calls += usize::from(signed_in);
            backend.signed_in.store(signed_in, Ordering::SeqCst);
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call.get("payload").cloned(),
                    },
                    &common::Unreachable,
                )
                .await;
            let pushes = std::mem::take(&mut *backend.pushes.lock().expect("pushes"));
            let effects = std::mem::take(&mut *backend.effects.lock().expect("effects"));
            got.push(json!({ "channel": channel, "result": answer, "pushes": pushes, "effects": effects }));
            want.push(json!({
                "channel": channel,
                "result": call["result"],
                "pushes": call["pushes"],
                "effects": call["effects"],
            }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        let got = minted(
            &json!({ "calls": got, "after": after, "files": listed(&root) }),
            &known,
            &mut ours,
        );
        let want = minted(
            &json!({ "calls": want, "after": case["after"], "files": case["filesAfter"] }),
            &known,
            &mut theirs,
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&path);
        if got != want {
            for (ours, theirs) in got["calls"]
                .as_array()
                .expect("calls")
                .iter()
                .zip(want["calls"].as_array().expect("calls"))
            {
                assert_eq!(ours, theirs, "{what}");
            }
            assert_eq!(got["after"], want["after"], "{what}: the rows");
            assert_eq!(got["files"], want["files"], "{what}: the files");
        }
    }
    assert!(signed_in_calls > 0, "no call was made signed in");
    let mut ported: Vec<&str> = connectors::CHANNELS.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "ported-connectors.json must record every channel the group ports, and only those"
    );
}

/// A request whose answer turns on what this cannot vouch for — a URL whose host UTS 46 decides
/// (not ASCII, or an `xn--` label: `url_parse.rs`, W8 LD-3), in a row or in the organisation's
/// policy — is handed to the backend unchanged, and nothing is written first.
#[tokio::test]
async fn what_this_cannot_vouch_for_is_handed_back_unwritten() {
    let path = common::migrated_file();
    let insert = |id: &str, name: &str, transport: &str, url: Option<&str>| {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute(
                "INSERT INTO mcp_servers (id, name, transport, command, url, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'x', ?4, 1, 1)",
                (id, name, transport, url),
            )
            .expect("a row");
    };
    let root = user_data();
    let backend = Arc::new(Backend::default());
    let router = connectors::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(7)),
            Arc::clone(&backend) as Arc<dyn Pusher>,
        )),
        Arc::new(Secrets {
            keychain: Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            user_data: root.clone(),
        }),
    );
    let ask = |channel: &str, payload: Value| {
        router.dispatch(
            Request {
                window: "main".into(),
                channel: channel.into(),
                payload: Some(payload),
            },
            &common::Unreachable,
        )
    };
    let back = |channel: &str| json!({ "handedBackToTheBackend": channel });
    let rows = || {
        common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &["mcp_servers".to_owned()],
        )
    };

    // A save whose URL is an internationalised host: nothing written, nothing announced.
    let before = rows();
    assert_eq!(
        ask(
            "mcpServers:save",
            json!({ "name": "idn", "transport": "http", "url": "https://bücher.example/mcp" })
        )
        .await,
        back("mcpServers:save")
    );
    assert_eq!(rows(), before);
    assert!(backend.pushes.lock().expect("pushes").is_empty());

    // A row with one, listed or switched.
    insert(
        "01900000-0000-7000-8000-000000000001",
        "idn",
        "sse",
        Some("http://xn--bcher-kva.example/sse"),
    );
    assert_eq!(
        ask("mcpServers:list", json!({})).await,
        back("mcpServers:list")
    );
    let before = rows();
    assert_eq!(
        ask(
            "mcpServers:setEnabled",
            json!({ "id": "01900000-0000-7000-8000-000000000001", "enabled": false })
        )
        .await,
        back("mcpServers:setEnabled")
    );
    assert_eq!(rows(), before);
    assert!(backend.pushes.lock().expect("pushes").is_empty());
    // The connectors list reads no URL, so it is answered here.
    assert_eq!(ask("connectors:list", json!({})).await["ok"], json!(true));

    // A published policy carrying one: the list, and a save or an archive of a row it publishes
    // on a signed-in desktop. A row it does not publish is answered here.
    let connection = rusqlite::Connection::open(&path).expect("the file");
    connection
        .execute("DELETE FROM mcp_servers", [])
        .expect("emptied");
    insert(
        "01900000-0000-7000-8000-000000000002",
        "mine",
        "stdio",
        None,
    );
    let policy = json!({ "mcpServers": [{
        "id": "01900000-0000-7000-8000-000000000002",
        "name": "mine",
        "config": { "transport": "http", "url": "https://bücher.example/mcp", "headers": {}, "auth": { "kind": "none" } },
    }] });
    connection
        .execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES ('policy.published', ?1, 1)",
            [policy.to_string()],
        )
        .expect("a policy");
    assert_eq!(
        ask("mcpServers:list", json!({})).await,
        back("mcpServers:list")
    );
    backend.signed_in.store(true, Ordering::SeqCst);
    let before = rows();
    assert_eq!(
        ask(
            "mcpServers:save",
            json!({ "id": "01900000-0000-7000-8000-000000000002", "name": "mine", "transport": "stdio", "command": "y" })
        )
        .await,
        back("mcpServers:save")
    );
    assert_eq!(
        ask(
            "mcpServers:archive",
            json!({ "id": "01900000-0000-7000-8000-000000000002" })
        )
        .await,
        back("mcpServers:archive")
    );
    assert_eq!(rows(), before);
    assert!(backend.pushes.lock().expect("pushes").is_empty());
    assert_eq!(
        ask(
            "mcpServers:save",
            json!({ "name": "other", "transport": "stdio", "command": "y" })
        )
        .await["data"]["saved"],
        json!(true)
    );
    assert_eq!(
        ask(
            "mcpServers:archive",
            json!({ "id": "01900000-0000-7000-8000-000000000009" })
        )
        .await["data"]["problem"],
        json!("That MCP server no longer exists.")
    );
    assert!(
        backend
            .asked
            .lock()
            .expect("asked")
            .iter()
            .all(|question| question == "isReplica")
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_file(&path);
}
