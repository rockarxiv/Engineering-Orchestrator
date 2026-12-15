//! W8 C4b's channels (rust/eo-core/src/core/channels/backends.rs) against what the TypeScript
//! backend answers, writes and pushes, recorded by
//! `apps/desktop/src/main/shell/ported.backends.test.ts`.
//!
//! The machine is the recording's: every sandbox the handlers asked, with the provider and the
//! binary they asked it of and the answer the stand-in gave, in order; each backend's small model
//! default as `defaultSmallModel` answered where no provider host runs; and an empty plan usage
//! store. A question the recording did not ask fails the replay.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

use eo_shell::core::channels::backends::{self, Asked, Machine};
use eo_shell::ported::store::Store;
use eo_shell::ported::write::Writer;
use eo_shell::router::Router;
use serde_json::{Value, json};

use super::common;

const FIXTURE: &str = "ported-backends.json";

/// Every sandbox the recording asked, in the order it asked them.
static SANDBOXES: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());

struct Recorded {
    small_models: Value,
}

impl Machine for Recorded {
    fn sandbox(&self, provider: &str, executable_path: Option<&str>) -> Asked<Option<Value>> {
        let asked = SANDBOXES
            .lock()
            .expect("the sandboxes")
            .pop_front()
            .unwrap_or_else(|| panic!("a sandbox the recording never asked: {provider}"));
        // `dispatchedRuntimePath` where nothing is installed, as when the recording ran: the
        // configured path for a runtime EO manages, nothing for any other backend.
        let executable_path = executable_path.filter(|_| matches!(provider, "claude" | "codex"));
        assert_eq!(
            (provider, executable_path),
            (
                asked["provider"].as_str().expect("provider"),
                asked["executablePath"].as_str()
            ),
            "the sandbox asked"
        );
        let answer = asked["answer"].clone();
        Box::pin(std::future::ready(
            Ok((!answer.is_null()).then_some(answer)),
        ))
    }

    fn live_models(&self, provider: &str) -> Asked<Option<Value>> {
        panic!("the recording asks no live model list ({provider})")
    }

    fn small_model_default(&self, backend: &str) -> Asked<Option<Value>> {
        Box::pin(std::future::ready(Ok(Some(
            self.small_models[backend].clone(),
        ))))
    }

    fn plan_usage(&self) -> Asked<Value> {
        Box::pin(std::future::ready(Ok(json!({ "backends": [] }))))
    }
}

/// The recording's role prompts, written where the handlers can be handed the directory.
fn prompts() -> std::path::PathBuf {
    static PROMPTS: OnceLock<std::path::PathBuf> = OnceLock::new();
    PROMPTS
        .get_or_init(|| {
            let dir = std::env::temp_dir()
                .join(format!("eo-ported-backends-prompts-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a prompts directory");
            for (file, text) in common::fixture(FIXTURE)["prompts"]
                .as_object()
                .expect("prompts")
            {
                std::fs::write(dir.join(file), text.as_str().expect("a prompt"))
                    .expect("a prompt file");
            }
            dir
        })
        .clone()
}

fn register(router: Router, _store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let recording = common::fixture(FIXTURE);
    backends::register_with(
        router,
        writer,
        prompts(),
        Arc::new(Recorded {
            small_models: recording["smallModelDefaults"].clone(),
        }),
    )
}

#[tokio::test]
async fn the_agents_backends_and_tools_channels_answer_write_and_push_as_the_typescript_does() {
    let recording = common::fixture(FIXTURE);
    {
        let mut sandboxes = SANDBOXES.lock().expect("the sandboxes");
        sandboxes.clear();
        for case in recording["cases"].as_array().expect("cases") {
            for call in case["calls"].as_array().expect("calls") {
                sandboxes.extend(call["sandbox"].as_array().expect("sandbox").iter().cloned());
            }
        }
    }
    common::replay_writes(FIXTURE, &backends::CHANNELS, register).await;
    assert!(
        SANDBOXES.lock().expect("the sandboxes").is_empty(),
        "every sandbox the recording asked is asked"
    );
}

#[test]
fn the_demo_provider_takes_the_route_the_typescript_takes_and_answers_the_same() {
    let recording = common::fixture(FIXTURE);
    let scripts = recording["demoScripts"].as_array().expect("demoScripts");
    assert!(!scripts.is_empty(), "{FIXTURE} records no demo script");
    for recorded in scripts {
        let context = recorded["context"].as_str().expect("context");
        assert_eq!(
            eo_pack_developer::demo::script(context),
            recorded["script"],
            "{context:?}"
        );
    }
}
