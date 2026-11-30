//! The ported channels against what the TypeScript backend answers (src/ported/mod.rs).
//!
//! `tests/fixtures/ported-*.json` are recorded from the real backend by
//! `apps/desktop/src/main/shell/portedChannels.test.ts`, which fails when they are not what it
//! answers today. Here every recorded request is replayed through the Rust handlers, in the
//! same window state, and must be answered identically.

use std::sync::{Arc, Mutex};

use eo_shell::ported::store::{SqliteStore, Store};
use eo_shell::ported::{self, platform::Platform};
use eo_shell::router::{Answer, Fallback, Request};
use serde_json::Value;

struct Recorded {
    version: String,
    main_window: bool,
    full_screen: bool,
    macos: bool,
    coloured: Mutex<Vec<(String, String)>>,
}

impl Platform for Recorded {
    fn version(&self) -> String {
        self.version.clone()
    }
    fn is_full_screen(&self) -> bool {
        self.main_window && self.full_screen
    }
    fn set_title_bar_colours(&self, color: &str, symbol_color: &str) -> bool {
        if self.macos || !self.main_window {
            return false;
        }
        if let Ok(mut coloured) = self.coloured.lock() {
            coloured.push((color.to_owned(), symbol_color.to_owned()));
        }
        true
    }
}

/// No ported channel may fall through to the backend.
struct Unreachable;

impl Fallback for Unreachable {
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel)
    }
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"))
}

#[tokio::test]
async fn the_platform_channels_answer_as_the_typescript_backend_does() {
    let recorded = fixture("ported-platform.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 100, "a recording of {} cases", cases.len());
    let mut channels = std::collections::BTreeSet::new();
    for case in cases {
        let state = &case["state"];
        let platform = Arc::new(Recorded {
            version: recorded["version"].as_str().expect("version").to_owned(),
            main_window: state["mainWindow"].as_bool().expect("mainWindow"),
            full_screen: state["fullScreen"].as_bool().expect("fullScreen"),
            macos: recorded["platform"] == "darwin",
            coloured: Mutex::new(Vec::new()),
        });
        let router = ported::router(Arc::clone(&platform) as Arc<dyn Platform>, no_store());
        let channel = case["channel"].as_str().expect("channel").to_owned();
        channels.insert(channel.clone());
        let answer = router
            .dispatch(
                Request {
                    window: "main".into(),
                    channel,
                    payload: case.get("payload").cloned(),
                },
                &Unreachable,
            )
            .await;
        assert_eq!(answer, case["result"], "{case}");
        // A colour is applied exactly when the answer says so.
        let applied = case["result"]["data"]["applied"] == true;
        assert_eq!(
            platform.coloured.lock().expect("lock").len(),
            usize::from(applied),
            "{case}"
        );
    }
    // Every channel the group ports was recorded.
    assert_eq!(channels.into_iter().collect::<Vec<_>>(), {
        let mut ported = ported::platform::CHANNELS.to_vec();
        ported.sort_unstable();
        ported
    });
}

#[tokio::test]
async fn on_macos_the_title_bar_is_never_coloured() {
    let platform = Arc::new(Recorded {
        version: "1.0.0".into(),
        main_window: true,
        full_screen: false,
        macos: true,
        coloured: Mutex::new(Vec::new()),
    });
    let answer = ported::router(Arc::clone(&platform) as Arc<dyn Platform>, no_store())
        .dispatch(
            Request {
                window: "main".into(),
                channel: "window:titleBar".into(),
                payload: Some(serde_json::json!({ "color": "#000000", "symbolColor": "#ffffff" })),
            },
            &Unreachable,
        )
        .await;
    assert_eq!(
        answer,
        serde_json::json!({ "ok": true, "data": { "applied": false } })
    );
    assert!(platform.coloured.lock().expect("lock").is_empty());
}

/// For the platform channels, which never read the database.
fn no_store() -> Arc<dyn Store> {
    Arc::new(SqliteStore::new("/nonexistent/eo.db".into()))
}

/// A platform the settings channels never ask.
fn no_platform() -> Arc<dyn Platform> {
    Arc::new(Recorded {
        version: String::new(),
        main_window: false,
        full_screen: false,
        macos: false,
        coloured: Mutex::new(Vec::new()),
    })
}

/// A database with EO's own schema: every migration the backend runs, in its journal's order,
/// split where drizzle splits them.
fn migrated() -> rusqlite::Connection {
    let folder = format!(
        "{}/../desktop/src/main/db/migrations",
        env!("CARGO_MANIFEST_DIR")
    );
    let journal: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{folder}/meta/_journal.json")).expect("the journal"),
    )
    .expect("the journal is JSON");
    let connection = rusqlite::Connection::open_in_memory().expect("a database");
    connection
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .expect("pragma");
    // The backend registers `eo_fold_case` on its connection (db/client.ts, EO-539), and one
    // migration fills a search table through it. Lowercase stands in: the tables are empty.
    connection
        .create_scalar_function(
            "eo_fold_case",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                Ok(context
                    .get::<Option<String>>(0)
                    .ok()
                    .flatten()
                    .map(|text| text.to_lowercase()))
            },
        )
        .expect("eo_fold_case");
    for entry in journal["entries"].as_array().expect("entries") {
        let tag = entry["tag"].as_str().expect("tag");
        let sql = std::fs::read_to_string(format!("{folder}/{tag}.sql")).expect("a migration");
        for statement in sql.split("--> statement-breakpoint") {
            if !statement.trim().is_empty() {
                connection
                    .execute_batch(statement)
                    .unwrap_or_else(|error| panic!("{tag}: {error}"));
            }
        }
    }
    connection
}

#[tokio::test]
async fn the_settings_reads_answer_as_the_typescript_backend_does() {
    let recorded = fixture("ported-settings.json");
    let cases = recorded["cases"].as_array().expect("cases");
    let mut channels = std::collections::BTreeSet::new();
    for case in cases {
        let connection = migrated();
        connection
            .execute("DELETE FROM projects", [])
            .expect("projects");
        for (key, value) in case["settings"].as_object().expect("settings") {
            connection
                .execute(
                    "INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (?1, ?2, 0)",
                    (key, value.to_string()),
                )
                .expect("a setting");
        }
        for project in case["projects"].as_array().expect("projects") {
            connection
                .execute(
                    "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (?1, ?2, ?2, ?3, ?3)",
                    (
                        project["id"].as_str().expect("id"),
                        project["keyPrefix"].as_str().expect("keyPrefix"),
                        project["createdAt"].as_i64().expect("createdAt"),
                    ),
                )
                .expect("a project");
        }
        let store: Arc<dyn Store> =
            Arc::new(SqliteStore::from_connection(connection).expect("a store"));
        let router = ported::router(no_platform(), store);
        for (channel, expected) in case["answers"].as_object().expect("answers") {
            channels.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: case.get("payload").cloned(),
                    },
                    &Unreachable,
                )
                .await;
            assert_eq!(&answer, expected, "{}: {channel}", case["what"]);
        }
    }
    assert_eq!(
        channels.into_iter().collect::<Vec<_>>(),
        ported::settings::CHANNELS.to_vec()
    );
}
