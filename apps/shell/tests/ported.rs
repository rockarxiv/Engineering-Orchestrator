//! The ported channels against what the TypeScript backend answers (src/ported/mod.rs).
//!
//! `tests/fixtures/ported-*.json` are recorded from the real backend by
//! `apps/desktop/src/main/shell/portedChannels.test.ts`, which fails when they are not what it
//! answers today. Here every recorded request is replayed through the Rust handlers, in the
//! same window state, and must be answered identically.

use std::sync::{Arc, Mutex};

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
        let router = ported::router(Arc::clone(&platform) as Arc<dyn Platform>);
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
    let answer = ported::router(Arc::clone(&platform) as Arc<dyn Platform>)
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
