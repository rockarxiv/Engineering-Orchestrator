//! The secrets the shell keeps (rust/eo-core/src/ported/secrets.rs) against what the TypeScript backend
//! answers and leaves on disk (`ported-secrets.json`, recorded by
//! apps/desktop/src/main/shell/ported.secrets.test.ts).
//!
//! Each case starts from its rows, its files under userData and its keychain, and every call
//! must answer as recorded and leave the same files. A file the two sides wrote differently is
//! held to holding the same secret: os_crypt's win32 format draws a fresh nonce for every value,
//! so it is decrypted, with the case's keys, and compared as text.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use eo_shell::link::Keychain;
use eo_shell::ported::secrets::{self, OsCrypt, Secrets};
use eo_shell::ported::store::Store;
use eo_shell::router::{Request, Router};
use serde_json::{Value, json};

use super::common;

const ROOTS: [&str; 3] = [
    "module-secrets",
    "organisation-secrets",
    "mcp-server-secrets",
];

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
        "eo-ported-secrets-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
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
fn listed(root: &Path) -> Vec<Value> {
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
            let mode = 0o644;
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
    out
}

/// The same files: the same paths and kinds and modes, and the same bytes — or, for a value
/// written with a fresh nonce, the same version and the same secret.
fn same_files(got: &[Value], want: &[Value], keys: &Keychain, what: &str) {
    let paths = |entries: &[Value]| -> Vec<String> {
        entries
            .iter()
            .map(|entry| entry["path"].as_str().expect("path").to_owned())
            .collect()
    };
    assert_eq!(paths(got), paths(want), "{what}: the files");
    let crypt = OsCrypt::from_keychain(&Keychain {
        available: true,
        ..keys.clone()
    });
    for (ours, theirs) in got.iter().zip(want) {
        assert_eq!(ours["dir"], theirs["dir"], "{what}: {}", theirs["path"]);
        if theirs["dir"] == true {
            continue;
        }
        #[cfg(unix)]
        assert_eq!(ours["mode"], theirs["mode"], "{what}: {}", theirs["path"]);
        if ours["base64"] == theirs["base64"] {
            continue;
        }
        let bytes = |entry: &Value| {
            base64::engine::general_purpose::STANDARD
                .decode(entry["base64"].as_str().expect("base64"))
                .expect("base64")
        };
        let (ours, theirs_bytes) = (bytes(ours), bytes(theirs));
        assert_eq!(
            ours.get(..3),
            theirs_bytes.get(..3),
            "{what}: {} is written in another version",
            theirs["path"]
        );
        assert_eq!(
            crypt.decrypt_string(&ours).expect("ours decrypts"),
            crypt
                .decrypt_string(&theirs_bytes)
                .expect("theirs decrypts"),
            "{what}: {} holds another secret",
            theirs["path"]
        );
    }
}

#[tokio::test]
async fn the_secrets_answer_and_leave_files_as_the_typescript_backend_does() {
    let recorded = common::fixture("ported-secrets.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    let mut seen = std::collections::BTreeSet::new();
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
        assert_eq!(
            listed(&root),
            case["files"].as_array().expect("files").clone(),
            "{what}: arranged"
        );
        let keys = keychain(&case["keychain"]);
        let environment: HashMap<String, String> = case["environment"]
            .as_object()
            .expect("environment")
            .iter()
            .map(|(name, value)| (name.clone(), value.as_str().expect("a value").to_owned()))
            .collect();
        let pushes = Arc::new(common::Pushes::default());
        let writer = Arc::new(eo_shell::ported::write::Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&pushes) as Arc<dyn eo_shell::ported::write::Pusher>,
        ));
        let router = secrets::register_with(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
            Arc::new(Secrets {
                keychain: keys.clone(),
                user_data: root.clone(),
            }),
            Arc::new(move |name: &str| environment.get(name).map(OsString::from)),
        );
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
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
            assert_eq!(
                answer,
                call["result"],
                "{what}: {channel} {}",
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
            let made = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let announced = std::mem::take(&mut *pushes.1.lock().expect("effects"));
            assert_eq!(
                Value::Array(made),
                call["pushes"],
                "{what}: {channel} pushed"
            );
            assert_eq!(
                Value::Array(announced),
                call["effects"],
                "{what}: {channel} announced"
            );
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
        assert_eq!(after, case["after"], "{what}: the rows");
        same_files(
            &listed(&root),
            case["filesAfter"].as_array().expect("filesAfter"),
            &keys,
            what,
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&path);
    }
    let mut ported: Vec<&str> = secrets::CHANNELS.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "ported-secrets.json must record every channel the group ports, and only those"
    );
}

#[tokio::test]
async fn the_production_registration_answers_from_the_process_environment() {
    // `register` reads the shell's own environment; PATH is set wherever tests run.
    let root = user_data();
    std::fs::create_dir_all(root.join("module-secrets")).expect("a store");
    std::fs::write(
        root.join("module-secrets/reference-P.json"),
        json!({ "variable": "PATH" }).to_string(),
    )
    .expect("a reference");
    let path = common::migrated_file();
    let router = secrets::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        Arc::new(eo_shell::ported::write::Writer::new(
            path.clone(),
            Arc::new(common::Frozen(0)),
            Arc::new(common::Pushes::default()),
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
    let answer = router
        .dispatch(
            Request {
                window: "main".into(),
                channel: "moduleSecrets:list".into(),
                payload: Some(json!({})),
            },
            &common::Unreachable,
        )
        .await;
    assert_eq!(answer["data"]["names"], json!(["P"]));
    assert_eq!(answer["data"]["references"][0]["available"], true);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_file(&path);
}
