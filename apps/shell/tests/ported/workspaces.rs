//! Workspaces and repositories (rust/eo-core/src/ported/workspaces.rs) against what the TypeScript backend
//! answers and writes (`ported-workspaces.json`, recorded by
//! apps/desktop/src/main/shell/ported.workspaces.test.ts).
//!
//! These channels ask the disk, so before each case the recorded tree (`disk`: two repositories
//! as `git init` left them, a worktree-style `.git` file, plain directories and a file) is made
//! again under a fresh temporary directory, and the case's Jira tokens under a fresh userData.
//! The tree's path is `<root>` in the recording: it is written in where the case starts (its
//! rows, what it asks) and written back out of what the shell answers and leaves, as the
//! recorder did with its own tree's path.
//!
//! Ids a write mints are held to being fresh and used where the TypeScript used them, as
//! `common::replay_writes` holds them, including ids written inside a value (a setting's JSON).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use eo_shell::link::Keychain;
use eo_shell::ported::secrets::Secrets;
use eo_shell::ported::store::Store;
use eo_shell::ported::workspaces;
use eo_shell::ported::write::{Pusher, Writer};
use eo_shell::router::{Request, Router};
use serde_json::{Value, json};

use super::common;

fn scratch(what: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "eo-ported-workspaces-{what}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("a directory");
    path
}

/// The recorded files and directories, under `root`.
fn arrange(root: &Path, entries: &Value) {
    std::fs::create_dir_all(root).expect("the root");
    for entry in entries.as_array().expect("entries") {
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

/// `value` with every `from` in its strings written `to`.
fn swap(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swap(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swap(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Where each UUID-shaped run of characters starts in `text`, leftmost first and not
/// overlapping, as `/[0-9a-f]{8}-…/gi` finds them.
fn uuids(text: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let shaped = |at: usize| {
        bytes.len() >= at + 36
            && (0..36).all(|offset| {
                let byte = bytes[at + offset];
                match offset {
                    8 | 13 | 18 | 23 => byte == b'-',
                    _ => byte.is_ascii_hexdigit(),
                }
            })
    };
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if shaped(at) {
            found.push(at..at + 36);
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

fn known(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for range in uuids(text) {
                into.insert(text[range].to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| known(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| known(item, into)),
        _ => {}
    }
}

/// Ids that were in neither the starting rows nor the requests, wherever they are written,
/// replaced by their order of first appearance.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) => {
            let mut out = String::new();
            let mut from = 0;
            for range in uuids(text) {
                let id = &text[range.clone()];
                out.push_str(&text[from..range.start]);
                if known.contains(id) {
                    out.push_str(id);
                } else {
                    let index = names.iter().position(|name| name == id).unwrap_or_else(|| {
                        names.push(id.to_owned());
                        names.len() - 1
                    });
                    out.push_str(&format!("<minted {index}>"));
                }
                from = range.end;
            }
            out.push_str(&text[from..]);
            Value::String(out)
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
async fn the_workspaces_answer_and_write_as_the_typescript_backend_does() {
    let recorded = common::fixture("ported-workspaces.json");
    let placeholder = recorded["root"].as_str().expect("root");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 20, "a recording of {} cases", cases.len());
    let mut seen = std::collections::BTreeSet::new();
    for case in cases {
        let what = case["what"].as_str().expect("what");
        let disk = scratch("disk");
        arrange(&disk, &recorded["disk"]);
        let root = disk.to_str().expect("a path that is text").to_owned();
        assert!(!root.contains(placeholder));

        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            eo_shell::ported::store::register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &swap(&case["tables"], placeholder, &root));
        }
        let user_data = scratch("user-data");
        arrange(&user_data.join("credentials"), &case["credentials"]);
        let pushes = Arc::new(common::Pushes::default());
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&pushes) as Arc<dyn Pusher>,
        ));
        let router = workspaces::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
            Arc::new(Secrets {
                keychain: keychain(&case["keychain"]),
                user_data: user_data.clone(),
            }),
        );

        let mut ids = HashSet::new();
        known(&case["tables"], &mut ids);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known(call.get("payload").unwrap_or(&Value::Null), &mut ids);
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call
                            .get("payload")
                            .map(|payload| swap(payload, placeholder, &root)),
                    },
                    &common::Unreachable,
                )
                .await;
            let made = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let announced = std::mem::take(&mut *pushes.1.lock().expect("effects"));
            got.push(swap(
                &json!({ "result": answer, "pushes": made, "effects": announced }),
                &root,
                placeholder,
            ));
            want.push(json!({ "result": call["result"], "pushes": call["pushes"], "effects": call["effects"] }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = swap(
            &common::snapshot(
                &rusqlite::Connection::open(&path).expect("the file"),
                &tables,
            ),
            &root,
            placeholder,
        );
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        let got = minted(&json!({ "calls": got, "after": after }), &ids, &mut ours);
        let want = minted(
            &json!({ "calls": want, "after": case["after"] }),
            &ids,
            &mut theirs,
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&disk);
        let _ = std::fs::remove_dir_all(&user_data);
        if got != want {
            let (got_calls, want_calls) = (&got["calls"], &want["calls"]);
            for (index, (ours, theirs)) in got_calls
                .as_array()
                .into_iter()
                .flatten()
                .zip(want_calls.as_array().into_iter().flatten())
                .enumerate()
            {
                assert_eq!(ours, theirs, "{what}: call {index}");
            }
            assert_eq!(got["after"], want["after"], "{what}: the rows");
        }
    }
    let mut ported: Vec<&str> = workspaces::CHANNELS.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "ported-workspaces.json must record every channel the group ports, and only those"
    );
}

#[test]
fn finds_ids_inside_a_value() {
    let text = r#""01900000-0000-7000-8000-000000000091" and 0000ffff-0000-7000-8000-00000000000A"#;
    let found: Vec<&str> = uuids(text).into_iter().map(|range| &text[range]).collect();
    assert_eq!(
        found,
        [
            "01900000-0000-7000-8000-000000000091",
            "0000ffff-0000-7000-8000-00000000000A"
        ]
    );
}

/// What the TypeScript answers in zod's or V8's own words is handed to the backend before
/// anything is written: a project holding a workspace its kind's schema refuses, when another
/// kind is attached to it; and a patch spread into lone surrogates.
#[tokio::test]
async fn what_only_the_backend_can_word_is_handed_back_unwritten() {
    let path = common::migrated_file();
    let project = "01900000-0000-7000-8000-000000000091";
    {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(&format!(
                "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('{project}', 'Shop', 'SHOP', 1, 1);
                 INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
                   VALUES ('01900000-0000-7000-8000-000000000a01', '{project}', 'git-worktree', '{{\"name\":5}}', 0, 1, 1);
                 INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
                   VALUES ('01900000-0000-7000-8000-000000000a02', NULL, 'scratch', '{{}}', 0, 1, 1);"
            ))
            .expect("rows");
    }
    let pushes = Arc::new(common::Pushes::default());
    let user_data = scratch("user-data");
    let router = workspaces::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(5)),
            Arc::clone(&pushes) as Arc<dyn Pusher>,
        )),
        Arc::new(Secrets {
            keychain: Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            user_data: user_data.clone(),
        }),
    );
    let before = common::snapshot(
        &rusqlite::Connection::open(&path).expect("the file"),
        &["workspaces".to_owned()],
    );
    for (channel, payload) in [
        (
            "workspaces:create",
            json!({ "kind": "scratch", "projectId": project }),
        ),
        (
            "workspaces:update",
            json!({ "id": "01900000-0000-7000-8000-000000000a02", "config": "a🔑" }),
        ),
    ] {
        let answer = router
            .dispatch(
                Request {
                    window: "main".into(),
                    channel: channel.into(),
                    payload: Some(payload),
                },
                &common::Unreachable,
            )
            .await;
        assert_eq!(answer, json!({ "handedBackToTheBackend": channel }));
    }
    assert!(pushes.0.lock().expect("pushes").is_empty());
    let after = common::snapshot(
        &rusqlite::Connection::open(&path).expect("the file"),
        &["workspaces".to_owned()],
    );
    assert_eq!(after, before);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&user_data);
}
