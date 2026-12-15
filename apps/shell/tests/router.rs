//! The router a launch with no Node backend answers its windows with (rust/W8.md, L1), held to
//! the contract: every channel `ipcContract` names (`packages/core/src/ipc.ts`, the record's and
//! the machine's) is answered by the core, so none reaches the refusal that stands where the
//! backend used to; and, with no pack installed, every channel the developer pack answers is
//! refused in the missing pack's words, naming the channel, while the core's own are still held.
//!
//! The pack registry is the process's, installed once, so the launch without the pack runs in a
//! child of this test binary that never composes one.

use std::path::PathBuf;
use std::sync::Arc;

use eo_shell::core::owns::every_subsystem;
use eo_shell::core::routes::{Routes, router};
use eo_shell::core::{self as eo_core_actor, CoreHandle};
use eo_shell::router::{Refusal, Request, Router, not_answered};
use serde_json::{Value, json};

/// What sends the child its part.
const WITHOUT_THE_PACK: &str = "EO_ROUTER_TEST_WITHOUT_THE_PACK";

/// The contract's channels no desktop's router holds, and why. Each is the record server's: what
/// an organisation's server answers a signed-in desktop over HTTP (`server/start.ts`), and still
/// the TypeScript's there (rust/eo-core/src/core/channels/record/mod.rs). No renderer invokes
/// one, so a launch with no backend refuses nothing a person can reach. An entry the router comes
/// to hold fails the test until it is taken off.
const THE_RECORD_SERVER_S: [&str; 4] = [
    "record:handleMessage",
    "record:handleMessageFor",
    "record:memory",
    "record:restoreMemoryConsolidation",
];

/// Every channel of `ipcContract`: the keys of `recordContract` and `machineContract`, read from
/// the contract's source, as the TypeScript evaluates them.
fn contract() -> Vec<String> {
    let path = format!(
        "{}/../../packages/core/src/ipc.ts",
        env!("CARGO_MANIFEST_DIR")
    );
    let source = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let channel = regex::Regex::new(r#"^  "([A-Za-z]+:[A-Za-z]+)":"#).expect("a pattern");
    let mut channels = Vec::new();
    for name in ["recordContract", "machineContract"] {
        let opening = format!("export const {name} = {{");
        let start = source
            .find(&opening)
            .unwrap_or_else(|| panic!("{path} no longer declares {name}"));
        let body = &source[start..];
        let end = body
            .find("\n} as const;")
            .unwrap_or_else(|| panic!("{name} no longer ends `}} as const;`"));
        channels.extend(
            body[..end]
                .lines()
                .filter_map(|line| channel.captures(line).map(|found| found[1].to_owned())),
        );
    }
    channels.sort();
    channels.dedup();
    channels
}

/// The developer pack's channels, as it lists them.
fn pack_channels() -> Vec<&'static str> {
    eo_shell::installed_packs()
        .iter()
        .flat_map(|pack| pack.channels().iter().copied())
        .collect()
}

struct Nowhere;

impl eo_shell::ported::write::Pusher for Nowhere {
    fn push(&self, _: &str, _: Value) {}
    fn effect(&self, _: Value) {}
    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("{question} was asked while the router was composed")
    }
    fn forward(&self, request: Request) -> eo_shell::router::Answer {
        panic!(
            "{} was handed back while the router was composed",
            request.channel
        )
    }
}

struct Headless;

impl eo_shell::ported::platform::Platform for Headless {
    fn version(&self) -> String {
        String::new()
    }
    fn is_full_screen(&self) -> bool {
        false
    }
    fn set_title_bar_colours(&self, _: &str, _: &str) -> bool {
        false
    }
}

struct Quiet;

impl eo_core_actor::Relay for Quiet {
    fn effect(&self, _: Value) {}
}

/// A core no call reaches: composing the router asks nothing of it.
fn core() -> CoreHandle {
    let clock: Arc<dyn eo_core_actor::Clock> =
        Arc::new(eo_core_actor::ManualClock::new(1_700_000_000_000));
    eo_core_actor::start(eo_core_actor::Config {
        owns: eo_core_actor::RustOwns::none(),
        ids: Arc::new(eo_core_actor::Sequential::new(Arc::clone(&clock))),
        clock,
        relay: Arc::new(Quiet),
        subsystems: Vec::new(),
    })
}

/// The router the Tauri shell composes for a launch that owns every subsystem and spawns no
/// backend.
fn node_free() -> Router {
    let user_data = PathBuf::from("/nonexistent/eo-router-test");
    router(Routes {
        platform: Arc::new(Headless),
        store: Arc::new(eo_shell::ported::store::Store::new(user_data.join("eo.db"))),
        writer: Arc::new(eo_shell::ported::write::Writer::new(
            user_data.join("eo.db"),
            Arc::new(eo_shell::ported::write::SystemClock),
            Arc::new(Nowhere),
        )),
        secrets: Arc::new(eo_shell::ported::secrets::Secrets {
            keychain: eo_shell::link::Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            user_data: user_data.clone(),
        }),
        prompts: user_data.join("prompts"),
        owns: every_subsystem(),
        core: core(),
        updates: eo_shell::core::view::Updates {
            packaged: false,
            manual: false,
        },
        backend: false,
    })
}

async fn refused(router: &Router, channel: &str) -> Value {
    router
        .dispatch(
            Request {
                window: "main".into(),
                channel: channel.to_owned(),
                payload: Some(json!({})),
            },
            &Refusal,
        )
        .await
}

#[test]
fn the_contract_is_read_whole() {
    let channels = contract();
    // `Object.keys(ipcContract).length` when this was written; the bound keeps a misread of the
    // source from passing as a smaller contract.
    assert!(channels.len() >= 343, "{} channels", channels.len());
    let pack = pack_channels();
    assert_eq!(pack.len(), 21, "the developer pack's channels: {pack:?}");
    for channel in pack {
        assert!(
            channels.iter().any(|named| named == channel),
            "the pack answers {channel}, which the contract does not name"
        );
    }
}

#[tokio::test]
async fn every_channel_of_the_contract_is_answered_by_the_core_with_no_backend() {
    eo_shell::compose();
    let router = node_free();
    let unheld: Vec<String> = contract()
        .into_iter()
        .filter(|channel| {
            !router.holds(channel) && !THE_RECORD_SERVER_S.contains(&channel.as_str())
        })
        .collect();
    assert!(
        unheld.is_empty(),
        "with no Node backend nothing answers these, and a window asking one is refused: {unheld:?}"
    );
    let held: Vec<&str> = THE_RECORD_SERVER_S
        .into_iter()
        .filter(|channel| router.holds(channel))
        .collect();
    assert!(
        held.is_empty(),
        "the core answers these now: take them off THE_RECORD_SERVER_S: {held:?}"
    );
    // And what the contract does not name is refused in the contract's error shape, by name.
    let answer = refused(&router, "nothing:here").await;
    assert_eq!(answer, not_answered("nothing:here"));
    assert_eq!(answer["ok"], json!(false));
    let message = answer["error"]["message"].as_str().expect("readable words");
    assert!(message.contains("\"nothing:here\""), "{message}");
    assert!(message.contains("EO_RUST=off"), "{message}");
}

#[test]
fn without_the_pack_every_pack_channel_is_refused_as_the_missing_pack_s() {
    let child = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            "the_launch_without_the_pack",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(WITHOUT_THE_PACK, "1")
        .output()
        .expect("this test binary runs again");
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&child.stderr)
    );
    // The filter matched the one test, so it ran rather than nothing.
    assert!(stdout.contains("1 passed"), "{stdout}");
}

/// [`without_the_pack_every_pack_channel_is_refused_as_the_missing_pack_s`]'s child: a process
/// that never composes a pack. Run on its own, outside that child, it has nothing to check.
#[tokio::test]
async fn the_launch_without_the_pack() {
    if std::env::var_os(WITHOUT_THE_PACK).is_none() {
        return;
    }
    assert!(eo_core::pack::installed().is_empty(), "a pack was composed");
    let router = node_free();
    let pack = pack_channels();
    let contract = contract();
    for channel in &pack {
        assert!(
            !router.holds(channel),
            "{channel} is held with no pack installed"
        );
        let answer = refused(&router, channel).await;
        assert_eq!(answer["ok"], json!(false), "{channel}: {answer}");
        let message = answer["error"]["message"].as_str().expect("readable words");
        assert!(
            message.starts_with(&format!(
                "No pack is installed, so nothing answers \"{channel}\"."
            )),
            "{channel}: {message}"
        );
    }
    // The core's own channels stay the core's.
    let unheld: Vec<&String> = contract
        .iter()
        .filter(|channel| {
            !pack.contains(&channel.as_str())
                && !THE_RECORD_SERVER_S.contains(&channel.as_str())
                && !router.holds(channel)
        })
        .collect();
    assert!(
        unheld.is_empty(),
        "with no pack, the core no longer answers these: {unheld:?}"
    );
}
