//! Invariant 12 in Rust (rust/CORE.md §3.6, rust/W8.md Q1a): *a capability reaches both backends,
//! or names the one it does not*.
//!
//! `apps/desktop/src/main/providers/providerParity.test.ts` holds every backend to one list of
//! capabilities, each with the one observation both must produce, and proves the Rust adapters
//! in `rust/eo-provider-host` through `rustProvider.ts` — Node's side of the link. Once Node goes
//! (rust/W8.md L1) that side is the core's `ProviderHostClient`, which nothing held to the list.
//! This is the list's second reader: the same `providers/capabilities.json`, so the two suites
//! cannot drift, and the proofs rewritten to drive the core's own client — the turn read
//! (`read`/`over`/`finish`) and pulled, steers, interrupts, the bearer leased and let go, the
//! nudge asked of the core's seam and spelled for the backend (EO-198), the core's usage tally —
//! against the same stand-ins the TypeScript proofs use: the SDK's `query` served across the link
//! (`runQuery`, PROTOCOL.md "The parity seam"), and `testing/fakeCodexAppServer.mjs` run by the
//! host for `codex app-server`. No model and no real CLI is ever started.
//!
//! **To add a capability, add it to `capabilities.json`.** Both backends then fail here, by name,
//! as they do in the TypeScript, until each has a proof producing the entry's observation; the
//! tests at the foot of this file prove that is not a tautology. A capability whose proofs are
//! still the TypeScript's alone is listed in [`NOT_YET`] with what its proof needs, and held as
//! failing for want of a proof: proving it while it is listed fails too, so the list shrinks
//! with the work rather than behind it.
//!
//! `EO_PARITY_ONLY=<part of a name>` holds only the capabilities it names; `EO_PARITY_SHOW=1`
//! prints what each proof showed.
//!
//! Needs the provider host built (`pnpm rust:provider-host`, or `EO_PROVIDER_HOST`) and `node`
//! for the app-server's stand-in; a missing one fails, saying which. Unix only, as the Rust
//! backends' TypeScript proofs are (`RUST_CLAUDE_SKIPPED` on Windows).

#![cfg(unix)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use eo_shell::core::clock::SystemClock;
use eo_shell::core::ids::Uuidv7;
use eo_shell::core::providers::admin_delivery::{AdminHost, AdminLease, admin_dispatch_for};
use eo_shell::core::providers::client::{
    AdminFn, ClaudeOptions, ClaudeProvider, CodexOptions, CodexProvider, ForkResult, HostTurn,
    Launch, ProviderHostClient, QueryInput, RemoteQuery, ReportFn, RunQueryFn, Seams, StandIn,
    TurnError, TurnOptions,
};
use eo_shell::core::providers::seams::{LocalFuture, NodeContext, SearchNudge, Unwired};
use eo_shell::core::supervisor::side_call_slots::AbortController;
use eo_shell::core::supervisor::usage_tally::{ThreadUsage, UsageTally};
use serde_json::{Map, Value, json};

// ── The list ────────────────────────────────────────────────────────

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root")
}

const LIST: &str = "apps/desktop/src/main/providers/capabilities.json";

#[derive(Clone, Debug)]
struct Capability {
    name: String,
    same: Value,
}

fn listed() -> Value {
    let text = std::fs::read_to_string(repo_root().join(LIST)).expect("capabilities.json");
    serde_json::from_str(&text).expect("capabilities.json is JSON")
}

fn capabilities() -> Vec<Capability> {
    listed()["capabilities"]
        .as_array()
        .expect("a list of capabilities")
        .iter()
        .map(|entry| Capability {
            name: entry["name"].as_str().expect("a name").to_owned(),
            same: entry["same"].clone(),
        })
        .collect()
}

/// `process.platform`, which the list's `$platformIsNot` names.
fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

/// Whether `actual` is what the list says, its markers read as what they stand for:
/// `{ "$any": "string" }` and `{ "$platformIsNot": "win32" }`. Numbers compare by value.
fn holds(expected: &Value, actual: &Value) -> bool {
    match expected {
        Value::Object(marker)
            if marker.len() == 1 && marker.get("$any") == Some(&json!("string")) =>
        {
            actual.is_string()
        }
        Value::Object(marker) if marker.len() == 1 && marker.contains_key("$platformIsNot") => {
            *actual == json!(marker["$platformIsNot"] != node_platform())
        }
        Value::Object(fields) => actual.as_object().is_some_and(|actual| {
            actual.len() == fields.len()
                && fields
                    .iter()
                    .all(|(key, value)| actual.get(key).is_some_and(|found| holds(value, found)))
        }),
        Value::Array(items) => actual.as_array().is_some_and(|actual| {
            actual.len() == items.len()
                && items
                    .iter()
                    .zip(actual)
                    .all(|(item, found)| holds(item, found))
        }),
        Value::Number(number) => actual
            .as_f64()
            .is_some_and(|found| Some(found) == number.as_f64()),
        other => other == actual,
    }
}

// ── Holding a backend to a capability ───────────────────────────────

/// Drives one adapter, against its stand-in, to the observation the list asks for.
type Proof = fn() -> LocalFuture<Value>;
type Proofs = BTreeMap<&'static str, Proof>;

macro_rules! proof {
    ($body:expr) => {
        (|| -> LocalFuture<Value> { Box::pin($body) }) as Proof
    };
}

const PROOF_TIMEOUT: Duration = Duration::from_secs(120);

/// Runs a proof on a thread of its own: the core's single-threaded runtime, and a panic or a
/// hang read as what it is rather than as the test's.
fn run(proof: Proof) -> Result<Value, String> {
    std::thread::spawn(move || {
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            tokio::task::LocalSet::new().block_on(&runtime, async {
                tokio::time::timeout(PROOF_TIMEOUT, proof()).await
            })
        }))
    })
    .join()
    .unwrap_or_else(Err)
    .map_err(|panic| {
        let said = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|said| (*said).to_owned()))
            .unwrap_or_default();
        format!("the proof panicked: {said}")
    })?
    .map_err(|_| format!("the proof did not finish in {}s", PROOF_TIMEOUT.as_secs()))
}

/// Holds one backend to one capability, its proof looked up by name as though any might be
/// missing — because the day somebody adds a capability, one is.
fn hold(
    capability: &Capability,
    backend: &str,
    proofs: &BTreeMap<&str, Proofs>,
) -> Result<(), String> {
    let Some(proof) = proofs
        .get(backend)
        .and_then(|own| own.get(capability.name.as_str()))
    else {
        return Err(format!(
            "The {backend} adapter has no proof of \"{}\". Every capability on the shared list must be shown on both backends \
             (invariant 12): add one to apps/shell/tests/provider_parity.rs, or take the capability away from both.",
            capability.name
        ));
    };
    let shown = run(*proof)?;
    if std::env::var_os("EO_PARITY_SHOW").is_some() {
        eprintln!("{backend} · {}: {shown}", capability.name);
    }
    if holds(&capability.same, &shown) {
        Ok(())
    } else {
        Err(format!(
            "{backend}: {} shows something else.\n  the list: {}\n  shown:    {}",
            capability.name, capability.same, shown
        ))
    }
}

/// Capabilities whose Rust proofs are still to be written, and what each needs. Held as failing
/// for want of a proof on both backends; a proof written for one fails until it leaves here.
const NOT_YET: &[(&str, &str)] = &[
    (
        "the learning review's tools",
        "a tool directory written by the core's plugin_directory and the eo server's listing (eoServer.mjs)",
    ),
    (
        "the learning review's skill tools",
        "EO's eo MCP server (eoServer.mjs) started over stdio and its tools listed and called",
    ),
    (
        "the learning review's refusals",
        "the review's refuseCallsExcept call classes, ported from REVIEW_CALL_CLASSES",
    ),
    (
        "the sandbox",
        "the stub sandbox environment (testing/sandboxEnvironment.ts) and Codex's effective-configuration check",
    ),
    (
        "the work fence",
        "a git checkout for the core's CallFence and the call classes of FENCE_CALL_CLASSES",
    ),
    (
        "secrets reaching servers",
        "a sealed secret store and the attached server's declared names (SEALED, serverSecrets.ts)",
    ),
    (
        "answer schemas sendable",
        "every answer action's schema from the registry and both backends' schema rules (answerSchemas.ts)",
    ),
    (
        "assistant cards",
        "ASSIST_ANSWERS_WITH_CARDS from testing/answerSchemas.ts",
    ),
    (
        "a trial plan beside a draft",
        "ASSIST_ANSWER_WITH_TRIAL from testing/answerSchemas.ts",
    ),
    (
        "reading a held template update",
        "EO's administrative MCP host answering pipeline_update_conflict",
    ),
    (
        "answering EO's messages",
        "EO's administrative MCP host over HTTP and a messages table to answer",
    ),
    (
        "debug capture",
        "sentCapture.ts's capture from above the adapter, and the one-shot describe modes",
    ),
    (
        "debug capture of the learning review",
        "sentCapture.ts's capture from above the adapter, and the one-shot describe modes",
    ),
    (
        "attaching files",
        "EO's eo MCP server (eoServer.mjs) listing attachment_add, and the write bridge",
    ),
    (
        "role-defined action schema",
        "outputSchemaFor over a role-defined registry (QA_REGISTRY)",
    ),
    ("warm start", "prewarm adoption observed on both stand-ins"),
    (
        "warm start under the admin bearer",
        "prewarm adoption under a bearer ledger",
    ),
    (
        "warm start on a process that died",
        "a warm stand-in that exits while it waits",
    ),
    (
        "scoped skills",
        "skills written by the core and read back where each backend reads them",
    ),
    (
        "skill load detection",
        "skills written by the core and the eo server's skill_read",
    ),
    (
        "an edited, an added and a removed skill on a resumed thread",
        "skills written by the core, edited between two turns",
    ),
    (
        "command-line tools in the opening prompt",
        "the core's cli_tools section over FOUND_CLI_TOOLS",
    ),
    (
        "a side call returns structured output",
        "a side call's lockdown read off both stand-ins",
    ),
    (
        "a side call streams its answer's words",
        "a side call's stream on both stand-ins",
    ),
    (
        "a side call wound down reports what it spent",
        "a side call wound down mid-answer on both stand-ins",
    ),
    (
        "a side call on a chosen model and reasoning effort",
        "a side call's model and effort read off both stand-ins",
    ),
    (
        "memory delivery and memory_read",
        "the memory section (memory/selection.ts) and the eo server's listing",
    ),
    (
        "memory_note",
        "the memory-writing block and the eo server's memory_note over the write bridge",
    ),
    (
        "memory used in an answer",
        "the implement and review schemas from the developer registry",
    ),
    (
        "pull request comment plans",
        "the plan schemas from the developer registry",
    ),
    (
        "agent writes through EO",
        "the agent write bridge (mcp/writeBridge.ts) and the eo server",
    ),
    (
        "repository_checkout",
        "the agent write bridge and the eo server's repository_checkout",
    ),
    (
        "reading the item's own files",
        "a migrated database the eo server reads attachments from",
    ),
    (
        "environment variables",
        "the run's variables through attachmentEnv and Codex's declared values",
    ),
    (
        "the PATH an agent is spawned with",
        "the login shell's search PATH (process/searchPath.ts) in the core",
    ),
    (
        "environment variables filling server names",
        "secrets, variables and organisation secrets layered as declaredNameLayers does",
    ),
    (
        "a turn EO stops reading is ended",
        "stub CLIs that ignore SIGTERM, as RUST_CLAUDE_OWN and RUST_CODEX_OWN use",
    ),
    (
        "a turn's whole process tree is ended",
        "the escaping descendants of testing/escapingDescendants.ts",
    ),
    (
        "a run's processes in a scope of its own",
        "the host's run scopes swapped for recording ones (`test` recordScopes)",
    ),
    (
        "a warm process's scope handed to its run",
        "the host's run scopes swapped for recording ones (`test` recordScopes)",
    ),
    (
        "a sign-in failure reported",
        "the recorded sign-in failures of testing/authErrorFixtures.ts",
    ),
    (
        "a suggested next message",
        "Codex's thread/sample and the suggestion reports",
    ),
    (
        "the index's own nudge",
        "the Rust pack's nudge over ported-index-for-agents.json, spelled for each backend",
    ),
];

fn not_yet(name: &str) -> Option<&'static str> {
    NOT_YET
        .iter()
        .find(|(listed, _)| *listed == name)
        .map(|(_, needs)| *needs)
}

fn every_proof() -> BTreeMap<&'static str, Proofs> {
    BTreeMap::from([("claude", claude_proofs()), ("codex", codex_proofs())])
}

/// Every capability on the list, held on `backend`; failures collected, so one run names them all.
fn backend_holds(backend: &str) {
    let proofs = every_proof();
    let only = std::env::var("EO_PARITY_ONLY").ok();
    let mut failures: Vec<String> = Vec::new();
    for capability in capabilities() {
        if only
            .as_deref()
            .is_some_and(|only| !capability.name.contains(only))
        {
            continue;
        }
        if let Some(needs) = not_yet(&capability.name) {
            match hold(&capability, backend, &proofs) {
                Err(said) if said.contains("has no proof of") => {}
                _ => failures.push(format!(
                    "\"{}\" is proved on {backend} and still listed in NOT_YET ({needs}): take it off the list",
                    capability.name
                )),
            }
            continue;
        }
        if let Err(said) = hold(&capability, backend, &proofs) {
            failures.push(said);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn claude_holds_every_capability_on_the_list() {
    backend_holds("claude");
}

#[test]
fn codex_holds_every_capability_on_the_list() {
    backend_holds("codex");
}

#[test]
fn the_list_is_one_list_and_every_proof_is_of_something_on_it() {
    let names: Vec<String> = capabilities()
        .into_iter()
        .map(|capability| capability.name)
        .collect();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "a capability is listed twice");
    for entry in listed()["capabilities"].as_array().expect("a list") {
        assert!(
            entry["what"].as_str().is_some_and(|what| what.len() > 40),
            "{} says too little of what it is",
            entry["name"]
        );
    }
    // A proof of a capability no longer on the list is a test that stopped running without
    // anybody deleting it; a NOT_YET entry for one is a gap that no longer exists.
    for (backend, proofs) in every_proof() {
        for name in proofs.keys() {
            assert!(
                names.iter().any(|listed| listed == name),
                "{backend} proves \"{name}\", which is not on the list"
            );
        }
    }
    for (name, needs) in NOT_YET {
        assert!(
            names.iter().any(|listed| listed == name),
            "NOT_YET names \"{name}\" ({needs}), which is not on the list"
        );
        assert!(
            needs.len() > 20,
            "NOT_YET's \"{name}\" does not say what its proof needs"
        );
    }
    // Both backends, the same capabilities: a proof on one only is the gap invariant 12 forbids.
    let proofs = every_proof();
    let claude: Vec<&&str> = proofs["claude"].keys().collect();
    let codex: Vec<&&str> = proofs["codex"].keys().collect();
    assert_eq!(claude, codex, "proved on one backend and not the other");
}

// ── The named absences ──────────────────────────────────────────────

#[test]
fn each_named_absence_holds_on_its_backend_is_still_absent_on_the_other_and_is_named() {
    let list = listed();
    let absent = list["absent"].as_array().expect("the named absences");
    let names: Vec<&str> = absent
        .iter()
        .filter_map(|absence| absence["name"].as_str())
        .collect();
    assert_eq!(
        names,
        ["hooks committed to the repository"],
        "the absences EO-929 names, each once"
    );
    let capability_names: Vec<String> = capabilities()
        .into_iter()
        .map(|capability| capability.name)
        .collect();
    for absence in absent {
        let name = absence["name"].as_str().expect("a name");
        let has = absence["has"].as_str().expect("has");
        let absent_on = absence["absentOn"].as_str().expect("absentOn");
        let proof = |backend: &str| -> Proof {
            match (name, backend) {
                ("hooks committed to the repository", "claude") => proof!(claude_absent_hooks()),
                ("hooks committed to the repository", "codex") => proof!(codex_absent_hooks()),
                _ => panic!("no proof of the named absence \"{name}\" on {backend}"),
            }
        };
        let shown = run(proof(has)).expect("the absence's proof");
        assert!(holds(&absence["same"], &shown), "{name} on {has}: {shown}");
        let lacking = run(proof(absent_on)).expect("the absence's proof");
        assert!(
            holds(&absence["lacking"], &lacking),
            "{absent_on} now carries \"{name}\": take it off `absent` and its notices away, and add it to the capabilities ({lacking})"
        );
        for named in absence["namedIn"].as_array().expect("namedIn") {
            let file = named["file"].as_str().expect("a file");
            let words = named["words"].as_str().expect("words");
            let text = std::fs::read_to_string(repo_root().join(file)).expect(file);
            assert!(text.contains(words), "{file} no longer says: {words}");
        }
        let measured = absence["measuredBy"].as_str().expect("measuredBy");
        assert!(repo_root().join(measured).is_file(), "{measured} is gone");
        assert!(
            !capability_names.iter().any(|listed| listed == name),
            "{name} is both absent and a capability"
        );
    }
}

// ── The suite refuses a capability only one backend can prove (not a tautology) ──

fn added() -> Capability {
    Capability {
        name: "a capability added today".into(),
        same: json!({ "works": true }),
    }
}

fn works() -> Proof {
    proof!(async { json!({ "works": true }) })
}

#[test]
fn fails_for_both_backends_when_a_capability_is_added_to_the_list_and_nothing_proves_it() {
    let proofs = every_proof();
    for backend in ["claude", "codex"] {
        let refused = hold(&added(), backend, &proofs).expect_err("nothing proves it");
        assert!(
            refused.contains(&format!(
                "The {backend} adapter has no proof of \"a capability added today\""
            )),
            "{refused}"
        );
    }
}

#[test]
fn goes_on_failing_for_the_backend_that_was_left_behind() {
    let only_claude = BTreeMap::from([
        (
            "claude",
            Proofs::from([("a capability added today", works())]),
        ),
        ("codex", Proofs::new()),
    ]);
    assert_eq!(hold(&added(), "claude", &only_claude), Ok(()));
    assert!(hold(&added(), "codex", &only_claude).is_err_and(|said| said.contains("no proof")));
}

#[test]
fn fails_a_backend_whose_proof_runs_and_shows_something_else() {
    let differs = BTreeMap::from([
        (
            "claude",
            Proofs::from([("a capability added today", works())]),
        ),
        (
            "codex",
            Proofs::from([(
                "a capability added today",
                proof!(async { json!({ "works": false }) }),
            )]),
        ),
    ]);
    assert!(
        hold(&added(), "codex", &differs).is_err_and(|said| said.contains("shows something else"))
    );
}

#[test]
fn passes_once_both_show_the_same_thing() {
    let both = BTreeMap::from([
        (
            "claude",
            Proofs::from([("a capability added today", works())]),
        ),
        (
            "codex",
            Proofs::from([("a capability added today", works())]),
        ),
    ]);
    assert_eq!(hold(&added(), "claude", &both), Ok(()));
    assert_eq!(hold(&added(), "codex", &both), Ok(()));
}

#[test]
fn reads_the_lists_markers_as_what_they_stand_for() {
    assert!(holds(&json!({ "$any": "string" }), &json!("abc")));
    assert!(!holds(&json!({ "$any": "string" }), &json!(1)));
    assert!(holds(
        &json!({ "$platformIsNot": "win32" }),
        &json!(cfg!(not(windows)))
    ));
    assert!(holds(&json!({ "a": 23 }), &json!({ "a": 23.0 })));
    assert!(!holds(&json!({ "a": 1 }), &json!({ "a": 1, "b": 2 })));
}

// ── What every proof drives ─────────────────────────────────────────

/// The provider host to prove the adapters in: `EO_PROVIDER_HOST`, or the release build
/// `pnpm rust:provider-host` makes, where the shell's own lookup finds it (`install.rs`).
fn provider_host() -> PathBuf {
    let host = std::env::var_os("EO_PROVIDER_HOST")
        .filter(|host| !host.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            repo_root().join("rust/eo-provider-host/target/release/eo-provider-host")
        });
    assert!(
        host.is_file(),
        "{} is not built: run `pnpm rust:provider-host` (or name one in EO_PROVIDER_HOST)",
        host.display()
    );
    host
}

/// `node`, which runs the app-server's stand-in.
fn node() -> String {
    std::env::var("EO_NODE")
        .ok()
        .filter(|node| !node.is_empty())
        .or_else(|| {
            std::env::var_os("PATH").and_then(|path| {
                std::env::split_paths(&path)
                    .map(|directory| directory.join("node"))
                    .find(|candidate| candidate.is_file())
                    .map(|found| found.to_string_lossy().into_owned())
            })
        })
        .expect("node, which runs the app-server's stand-in, is not on the PATH (or name it in EO_NODE)")
}

/// Node's context for a turn, as `nodeContext()` reads it: this process's.
struct Here;

impl NodeContext for Here {
    fn node(&self) -> Value {
        let env: Map<String, Value> = std::env::vars()
            .map(|(key, value)| (key, json!(value)))
            .collect();
        json!({
            "env": env,
            "execPath": node(),
            "cwd": std::env::current_dir().map(|cwd| cwd.to_string_lossy().into_owned()).unwrap_or_default(),
            "home": std::env::var("HOME").unwrap_or_default(),
            "spawnPath": null,
            "eoBinary": null,
            "supervisor": null,
        })
    }
}

fn client() -> ProviderHostClient {
    ProviderHostClient::new(
        Launch::binary(provider_host()),
        Seams {
            node: Rc::new(Here),
            fence: Rc::new(Unwired),
            ids: Arc::new(Uuidv7),
            clock: Arc::new(SystemClock),
            date_parse: Rc::new(|_: &str| None),
        },
    )
}

/// An object with `extra`'s keys over `base`'s.
fn merged(base: Value, extra: Value) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    if let Value::Object(extra) = extra {
        out.extend(extra);
    }
    Value::Object(out)
}

/// `startOpts`, with `extra` over it.
fn start_opts(extra: Value) -> TurnOptions {
    TurnOptions::of(merged(
        json!({ "instructions": "You are the implementer.", "context": "EO-1: do the thing", "cwd": "/tmp/wt" }),
        extra,
    ))
}

fn in_wt() -> TurnOptions {
    TurnOptions::of(json!({ "cwd": "/tmp/wt" }))
}

/// Every event of a turn, and what it threw, if it did.
async fn collect(turn: &HostTurn) -> (Vec<Value>, Option<TurnError>) {
    let mut events = Vec::new();
    loop {
        match turn.next_event().await {
            None => return (events, None),
            Some(Ok(event)) => events.push(event),
            Some(Err(error)) => return (events, Some(error)),
        }
    }
}

async fn events_of(turn: &HostTurn) -> Vec<Value> {
    collect(turn).await.0
}

async fn thrown_by(turn: &HostTurn) -> TurnError {
    collect(turn).await.1.expect("the turn to throw")
}

/// Lets what the host said last reach the stand-ins' tasks.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

fn types(events: &[Value]) -> Vec<Value> {
    events.iter().map(|event| event["type"].clone()).collect()
}

/// What the supervisor makes of a turn: the first `result`, or the first error not marked
/// non-fatal (EO-369), whichever comes first.
fn outcome_of(events: &[Value]) -> Value {
    for event in events {
        if event["type"] == "result" {
            return json!({ "kind": "result", "data": event["data"] });
        }
        if event["type"] == "error" && event["fatal"] != false {
            return json!({ "kind": "error", "message": event["message"] });
        }
    }
    json!({ "kind": "none" })
}

fn lost_thread(backend: &str, lost: &TurnError, other: &TurnError) -> Value {
    let (found, thread, provider) = match lost {
        TurnError::ThreadNotFound {
            thread_id,
            provider,
        } => (true, json!(thread_id), json!(provider)),
        _ => (false, Value::Null, Value::Null),
    };
    json!({
        "threadNotFound": found,
        "threadId": thread,
        "namesItsBackend": provider == backend,
        "anotherFailureIsLost": matches!(other, TurnError::ThreadNotFound { .. }),
    })
}

/// A fork's result read as its caller reads it, and its events.
async fn fork_read(forked: Result<ForkResult, String>) -> (Value, Vec<Value>) {
    match forked.expect("a fork") {
        ForkResult::Opened {
            thread_id,
            read,
            turn,
        } => {
            let mut events = read;
            events.extend(events_of(&turn).await);
            (json!({ "ok": true, "threadId": thread_id }), events)
        }
        ForkResult::Failed {
            reason, thread_id, ..
        } => (
            json!({ "ok": false, "reason": reason, "threadId": thread_id }),
            Vec::new(),
        ),
    }
}

fn fork_observed(
    asked: Value,
    forked: &Value,
    events: &[Value],
    missing: &Value,
    other: &Value,
) -> Value {
    let refusal = |result: &Value| {
        if result["ok"] == true {
            json!({ "ok": true })
        } else {
            json!({ "ok": false, "reason": result["reason"], "threadId": result["threadId"] })
        }
    };
    let ok = forked["ok"] == true;
    let first = events
        .iter()
        .position(|event| event["type"] == "thread_started");
    let output = events.iter().position(|event| event["type"] == "output");
    let named_first = ok
        && first.is_some_and(|first| {
            events[first]["threadId"] == forked["threadId"]
                && output.is_some_and(|output| output > first)
        });
    json!({
        "asked": asked,
        "fork": { "ok": ok, "ownId": ok && forked["threadId"] != "thr-persisted", "namedFirst": named_first },
        "outcome": outcome_of(events),
        "missing": refusal(missing),
        "otherRefusal": refusal(other),
    })
}

/// Everything from the event after `from` through the first error: how an interrupted turn winds down.
fn wind_down(events: &[Value], from: &str) -> Map<String, Value> {
    let after = events
        .iter()
        .position(|event| event["type"] == from)
        .map_or(0, |at| at + 1);
    let tail = &events[after..];
    let through = &tail[..tail
        .iter()
        .position(|event| event["type"] == "error")
        .map_or(0, |at| at + 1)];
    let usage = through.iter().find(|event| event["type"] == "usage");
    let error = through.iter().find(|event| event["type"] == "error");
    let mut out = Map::new();
    out.insert("windDown".into(), json!(types(through)));
    out.insert(
        "tokensCounted".into(),
        json!(
            usage.is_some_and(|usage| usage["tokensIn"].as_f64() > Some(0.0)
                && usage["tokensOut"].as_f64() > Some(0.0))
        ),
    );
    out.insert(
        "retryable".into(),
        error.map_or(json!(false), |error| error["retryable"].clone()),
    );
    out
}

fn quota_readings(backend: &str, events: &[Value]) -> Value {
    let readings: Vec<Value> = events
        .iter()
        .filter(|event| event["type"] == "quota")
        .map(|event| {
            // Each backend names its windows its own way (`five_hour`, `5_hour`); that one is
            // named at all is what the two share.
            json!({
                "ownBackend": event["provider"] == backend,
                "windowNamed": event["window"] != "" && event["window"] != "unknown",
                "utilization": event["utilization"],
                "status": event["status"],
                "resetsAt": event["resetsAt"],
            })
        })
        .collect();
    json!({ "readings": readings })
}

fn server_reports(events: &[Value]) -> Value {
    let reports: Vec<Value> = events
        .iter()
        .filter(|event| event["type"] == "server_status")
        .map(|event| {
            // Claude registers a plugin-delivered server as `plugin:<plugin>:<server>`; the last
            // segment is the name it was attached under, which is Codex's.
            let servers: Vec<Value> = event["servers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|server| {
                    json!({
                        "name": server["name"].as_str().unwrap_or_default().rsplit(':').next(),
                        "status": server["status"],
                    })
                })
                .collect();
            json!(servers)
        })
        .collect();
    let at = |kind: &str| events.iter().position(|event| event["type"] == kind);
    json!({
        "reports": reports,
        "beforeTheAgentSpoke": match (at("server_status"), at("output")) {
            (Some(status), Some(output)) => status < output,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (None, None) => false,
        },
    })
}

fn interception(events: &[Value]) -> Value {
    let at = events
        .iter()
        .position(|event| event["type"] == "search_interception");
    let Some(at) = at else {
        return json!({ "around": [], "joinedToTheCall": false, "interception": null, "outcome": outcome_of(events) });
    };
    let around = &events[at.saturating_sub(1)..(at + 2).min(events.len())];
    let ids: Vec<&Value> = around.iter().map(|event| &event["callId"]).collect();
    let fired = &events[at];
    json!({
        "around": types(around),
        "joinedToTheCall": ids.iter().all(|id| id.is_string() && *id == ids[0]),
        "interception": { "tool": fired["tool"], "kind": fired["kind"], "needle": fired["needle"], "suggestion": fired["suggestion"] },
        "outcome": outcome_of(events),
    })
}

fn cost(events: &[Value]) -> Value {
    let Some(usage) = events.iter().find(|event| event["type"] == "usage") else {
        return json!({ "priced": false, "unpriced": false });
    };
    let cents = usage["costCents"].as_f64();
    json!({
        "priced": cents.is_some_and(|cents| cents.fract() == 0.0 && cents > 0.0),
        "unpriced": usage.get("unpriced").is_some_and(|unpriced| !unpriced.is_null()),
    })
}

fn streamed(events: &[Value]) -> Value {
    let written: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "output_delta" || event["type"] == "output")
        .collect();
    let finished = written.iter().find(|event| event["type"] == "output");
    json!({
        "deltas": written.iter().filter(|event| event["type"] == "output_delta").map(|event| json!({ "stream": event["stream"], "text": event["text"] })).collect::<Vec<_>>(),
        "finished": finished.map_or(Value::Null, |event| json!({ "type": "output", "text": event["text"] })),
        "order": written.iter().map(|event| event["type"].clone()).collect::<Vec<_>>(),
    })
}

fn reasoned(events: &[Value]) -> Map<String, Value> {
    fn of<'a>(events: &'a [Value], kind: &'static str) -> impl Iterator<Item = &'a Value> {
        events.iter().filter(move |event| event["type"] == kind)
    }
    let mut out = Map::new();
    out.insert(
        "reasoning".into(),
        json!(
            of(events, "reasoning")
                .map(|event| event["text"].clone())
                .collect::<Vec<_>>()
        ),
    );
    out.insert(
        "deltas".into(),
        json!(
            of(events, "output_delta")
                .map(|event| json!({ "stream": event["stream"], "text": event["text"] }))
                .collect::<Vec<_>>()
        ),
    );
    out.insert(
        "outputs".into(),
        json!(
            of(events, "output")
                .map(|event| event["text"].clone())
                .collect::<Vec<_>>()
        ),
    );
    out
}

/// Whether a call was known to be open while the tool was at work, and closed once the turn was
/// over, read as the inactivity guard reads the events (`noteActivity`).
fn running_tool_seen(events: &[Value]) -> Value {
    let mut open: Vec<String> = Vec::new();
    let along: Vec<bool> = events
        .iter()
        .map(|event| {
            let text = |key: &str| event[key].as_str().map(str::to_owned);
            if event["type"] == "heartbeat" && event["callStarted"].is_string() {
                open.extend(text("callStarted"));
            } else if event["type"] == "tool_call" && event["callId"].is_string() {
                open.extend(text("callId"));
            } else if event["type"] == "tool_result" && event["callId"].is_string() {
                let id = text("callId").unwrap_or_default();
                open.retain(|call| *call != id);
            }
            !open.is_empty()
        })
        .collect();
    let mid_call = events.iter().position(|event| {
        event["type"] == "heartbeat" && event.get("callStarted").is_none_or(Value::is_null)
    });
    json!({
        "openWhileRunning": mid_call.is_some_and(|at| along[at]),
        "closedAfter": along.last() == Some(&false),
    })
}

fn retry_announced(events: &[Value]) -> Value {
    let retry = events.iter().find(|event| event["type"] == "retrying");
    json!({
        "retrying": retry.is_some(),
        "saysWhy": retry.is_some_and(|retry| retry["reason"].as_str().is_some_and(|reason| !reason.is_empty())),
        "failed": events.iter().any(|event| event["type"] == "error"),
        "outcome": outcome_of(events),
    })
}

fn budget_held(held_while_running: bool, events: &[Value]) -> Value {
    json!({
        "heldWhileRunning": held_while_running,
        "budgetStop": events.iter().any(|event| event["type"] == "error" && event["budget"] == true),
        "spendRecorded": events.iter().any(|event| event["type"] == "usage" && event["tokensIn"].as_f64() > Some(0.0)),
        "failedOtherwise": events.iter().any(|event| event["type"] == "error" && event["budget"] != true),
    })
}

/// What two runs on one thread are recorded as (EO-490), through the core's own tally, the second
/// told what the first recorded as `driveToCompletion` tells a resumed run.
fn recorded_on_thread(first: &[Value], second: &[Value]) -> Value {
    let recorded = |events: &[Value], earlier: Option<ThreadUsage>| {
        let mut tally = UsageTally::new(earlier);
        for event in events.iter().filter(|event| event["type"] == "usage") {
            tally.record(event);
        }
        tally.totals()
    };
    let one = recorded(first, None);
    let two = recorded(second, Some(ThreadUsage::of(&one.to_json())));
    json!({
        "firstRun": { "tokensIn": one.tokens_in, "tokensOut": one.tokens_out },
        "secondRun": { "tokensIn": two.tokens_in, "tokensOut": two.tokens_out },
        "secondChargedOnlyItsOwn": two.cost_cents > 0.0 && two.cost_cents < one.cost_cents,
    })
}

// ── The administrative bearer (EO-444, EO-700) ──────────────────────

/// The administrative host a proof leases bearers from, each counted as it is let go.
#[derive(Default)]
struct Leases {
    minted: RefCell<Vec<(String, Option<String>)>>,
    released: Rc<RefCell<Vec<String>>>,
}

impl AdminHost for Leases {
    fn url(&self) -> Option<String> {
        Some("http://127.0.0.1:9/mcp".into())
    }
    fn lease(&self, _: Option<&str>, directory: Option<&str>) -> AdminLease {
        let token = format!("turn-bearer-{}", self.minted.borrow().len() + 1);
        self.minted
            .borrow_mut()
            .push((token.clone(), directory.map(str::to_owned)));
        let released = Rc::clone(&self.released);
        let gone = token.clone();
        AdminLease::new(
            token,
            Rc::new(move || released.borrow_mut().push(gone.clone())),
        )
    }
}

impl Leases {
    /// `admin(directory)`, through the core's grant check (invariant 11): a system agent's.
    fn admin(self: &Rc<Self>) -> AdminFn {
        let leases = Rc::clone(self);
        Rc::new(move |directory: Option<&str>| {
            admin_dispatch_for(
                &json!({ "id": "system-agent-444", "config": { "allowedTools": ["mcp__eo_admin"] } }),
                Some(&*leases),
                directory,
            )
        })
    }
    fn released(&self) -> usize {
        self.released.borrow().len()
    }
    fn held(&self) -> usize {
        self.minted
            .borrow()
            .iter()
            .filter(|(token, _)| !self.released.borrow().contains(token))
            .count()
    }
    fn leased_for(&self, token: &Value) -> Value {
        self.minted
            .borrow()
            .iter()
            .find(|(minted, _)| Some(minted.as_str()) == token.as_str())
            .and_then(|(_, directory)| directory.clone())
            .map_or(Value::Null, Value::String)
    }

    /// One turn, drained: whether its bearer was let go while the CLI was still at work — every
    /// event but the result — and how many were let go in all.
    async fn turn(&self, turn: &HostTurn) -> (bool, usize) {
        let before = self.released();
        let mut early = false;
        while let Some(Ok(event)) = turn.next_event().await {
            if event["type"] != "result" && self.released() != before {
                early = true;
            }
        }
        (early, self.released() - before)
    }
}

fn bearer_observation(bearers: Vec<Value>, turns: &[(bool, usize)]) -> Value {
    json!({
        "bearers": bearers,
        "releasedBeforeTheTurnWasOver": turns.iter().map(|(early, _)| *early).collect::<Vec<_>>(),
        "releasedOnceItWas": turns.iter().map(|(_, after)| *after).collect::<Vec<_>>(),
    })
}

// ── Claude: the SDK's `query`, served across the link ───────────────

/// One query the host opened: the options the Rust adapter built, and every user message it said.
#[derive(Default)]
struct Call {
    options: Value,
    said: Vec<Value>,
}

type Calls = Rc<RefCell<Vec<Rc<RefCell<Call>>>>>;

/// A stand-in for `query` that plays `play`, keeping what it was called with.
fn sdk_query(
    play: impl Fn(RemoteQuery, Rc<RefCell<Call>>) -> LocalFuture<()> + 'static,
) -> (RunQueryFn, Calls) {
    let calls: Calls = Rc::default();
    let kept = Rc::clone(&calls);
    let run: RunQueryFn = Rc::new(move |query: RemoteQuery| {
        let call = Rc::new(RefCell::new(Call {
            options: query.options.clone(),
            said: Vec::new(),
        }));
        kept.borrow_mut().push(Rc::clone(&call));
        tokio::task::spawn_local(play(query, call));
    });
    (run, calls)
}

/// Keeps what the adapter says into the query until the prompt ends.
async fn listen(query: &mut RemoteQuery, call: &Rc<RefCell<Call>>) {
    while let Some(input) = query.next_input().await {
        match input {
            QueryInput::Message(message) => call.borrow_mut().said.push(message),
            QueryInput::End { .. } | QueryInput::Abort => break,
        }
    }
}

/// A `query` that plays `messages` (`scripted`).
fn scripted(messages: Vec<Value>) -> (RunQueryFn, Calls) {
    sdk_query(move |mut query, call| {
        let messages = messages.clone();
        Box::pin(async move {
            for message in messages {
                query.say(message);
            }
            query.end(None);
            listen(&mut query, &call).await;
        })
    })
}

/// A `query` that fails the way a real one does, on its first message (`refusing`).
fn refusing(error: &'static str) -> RunQueryFn {
    sdk_query(move |query, _| {
        Box::pin(async move {
            query.end(Some(error));
        })
    })
    .0
}

fn claude(client: &ProviderHostClient, run_query: RunQueryFn) -> ClaudeProvider {
    client.register_claude(ClaudeOptions {
        run_query: Some(run_query),
        enable_comment_tool: Some(false),
        ..ClaudeOptions::default()
    })
}

async fn claude_turn(messages: Vec<Value>, extra: Value) -> Vec<Value> {
    let client = client();
    let turn = claude(&client, scripted(messages).0)
        .start(&start_opts(extra))
        .expect("a turn");
    events_of(&turn).await
}

/// The text of a user message the query was handed (`textOf`).
fn text_of(message: &Value) -> Value {
    match &message["message"]["content"] {
        Value::String(text) => json!(text),
        Value::Array(blocks) => json!(
            blocks
                .iter()
                .map(|block| block["text"].as_str().unwrap_or_default())
                .collect::<String>()
        ),
        _ => Value::Null,
    }
}

fn first_said(calls: &Calls, at: usize) -> Value {
    calls
        .borrow()
        .get(at)
        .and_then(|call| call.borrow().said.first().map(text_of))
        .unwrap_or(Value::Null)
}

fn option(calls: &Calls, at: usize, key: &str) -> Value {
    calls
        .borrow()
        .get(at)
        .map_or(Value::Null, |call| call.borrow().options[key].clone())
}

mod sdk {
    use serde_json::{Value, json};

    use super::merged;

    pub fn init(extra: Value) -> Value {
        merged(
            json!({ "type": "system", "subtype": "init", "session_id": "sess-1" }),
            extra,
        )
    }
    pub fn says(text: &str) -> Value {
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] }, "session_id": "sess-1" })
    }
    pub fn calls(id: &str, name: &str, input: Value) -> Value {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] }, "session_id": "sess-1" })
    }
    pub fn answers(id: &str, content: &str) -> Value {
        json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": false, "content": content }] }, "parent_tool_use_id": null, "session_id": "sess-1" })
    }
    pub fn result(overrides: Value) -> Value {
        merged(
            json!({ "type": "result", "subtype": "success", "result": "done", "total_cost_usd": 0.0234, "usage": { "input_tokens": 1_200, "output_tokens": 340 }, "session_id": "sess-1" }),
            overrides,
        )
    }
    pub fn rate_limit(info: Value) -> Value {
        json!({ "type": "rate_limit_event", "rate_limit_info": info, "uuid": "u-1", "session_id": "sess-1" })
    }
    pub fn stream(event: Value) -> Value {
        json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null, "uuid": "u-s", "session_id": "sess-1" })
    }
    pub fn tool_progress() -> Value {
        json!({ "type": "tool_progress", "tool_use_id": "call-1", "tool_name": "Bash", "parent_tool_use_id": null, "elapsed_time_seconds": 30, "uuid": "u-1", "session_id": "sess-1" })
    }
}

const VERDICT_SCHEMA: &str = r#"{ "type": "object", "properties": { "verdict": { "type": "string" } }, "required": ["verdict"] }"#;
const OPTIONAL_NOTE_SCHEMA: &str = r#"{ "type": "object", "properties": { "verdict": { "type": "string" }, "note": { "type": "string" } }, "required": ["verdict"] }"#;
const RESETS_AT: u64 = 1_791_472_136;
const LOST: &str = "Claude Code process exited with code 1\nstderr: No conversation found with session ID: thr-gone";
const OVERLOADED: &str = "Claude Code process exited with code 1\nstderr: overloaded_error";

fn schema(text: &str) -> Value {
    serde_json::from_str(text).expect("a schema")
}

/// An index that names its tools and can be asked what it holds (EO-173); `knows` crosses as a flag.
fn repository_mcp() -> Value {
    json!({
        "name": "repo",
        "command": "/opt/eo/index-tool",
        "args": ["serve", "--mcp"],
        "env": {},
        "answers": { "symbol": "idx_symbol", "area": "idx_area", "reach": ["idx_callers"], "files": "idx_files" },
        "knows": true,
    })
}

const SEARCH: &str = "grep -rn x .";

/// The caller's judgement of a broad search, the same on both backends (`alwaysNudge`).
struct AlwaysNudge;

impl SearchNudge for AlwaysNudge {
    fn nudge(
        &self,
        _: &Value,
        _: &str,
        _: &Value,
        _: &str,
        _: &str,
    ) -> LocalFuture<Result<Value, String>> {
        Box::pin(async { Ok(json!({ "kind": "symbol", "needle": "x", "nudge": "use the index" })) })
    }
}

fn claude_proofs() -> Proofs {
    Proofs::from([
        ("start", proof!(claude_start())),
        ("resume", proof!(claude_resume())),
        ("lost thread", proof!(claude_lost_thread())),
        ("thread forking", proof!(claude_thread_forking())),
        ("non-fatal warning", proof!(claude_non_fatal_warning())),
        (
            "interrupt with usage on escalation",
            proof!(claude_interrupt()),
        ),
        ("steering", proof!(claude_steering())),
        ("steering with files", proof!(claude_steering_with_files())),
        (
            "instructions outside the user turn",
            proof!(claude_instructions()),
        ),
        ("quota reading", proof!(claude_quota_reading())),
        ("MCP startup status", proof!(claude_mcp_startup())),
        ("search interception", proof!(claude_search_interception())),
        (
            "optional answer fields",
            proof!(claude_optional_answer_fields()),
        ),
        ("cost reported", proof!(claude_cost())),
        ("streaming words", proof!(claude_streaming_words())),
        ("reasoning on request", proof!(claude_reasoning())),
        ("admin bearer per turn", proof!(claude_admin_bearer())),
        (
            "uploading files from the turn's directory",
            proof!(claude_turn_directory()),
        ),
        ("work in progress", proof!(claude_work_in_progress())),
        ("a tool known to be running", proof!(claude_tool_running())),
        ("compaction reported", proof!(claude_compaction())),
        ("a turn held to its budget", proof!(claude_budget())),
        ("a retry announced", proof!(claude_retry())),
        ("unread turn", proof!(claude_unread_turn())),
        ("backend memory off", proof!(claude_memory_off())),
        ("a resumed run's own usage", proof!(claude_resumed_usage())),
        ("a fork's own usage", proof!(claude_fork_usage())),
    ])
}

async fn claude_start() -> Value {
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::says(r#"{"verdict":"approve"}"#),
            sdk::result(json!({ "structured_output": { "verdict": "approve" } })),
        ],
        json!({ "outputSchema": schema(VERDICT_SCHEMA) }),
    )
    .await;
    json!({
        "events": types(&events),
        "threadNamed": events.first().is_some_and(|first| first["type"] == "thread_started" && first["threadId"] == "sess-1"),
        "outcome": outcome_of(&events),
    })
}

async fn claude_resume() -> Value {
    let client = client();
    let (run, calls) = scripted(vec![
        sdk::says("continued"),
        sdk::result(json!({ "result": "continued" })),
    ]);
    let turn = claude(&client, run)
        .resume("thr-persisted", "the human replied", &in_wt())
        .expect("a turn");
    let events = events_of(&turn).await;
    settle().await;
    json!({
        "asked": { "threadId": option(&calls, 0, "resume"), "cwd": option(&calls, 0, "cwd"), "message": first_said(&calls, 0) },
        "outcome": outcome_of(&events),
    })
}

async fn claude_lost_thread() -> Value {
    // How it really arrives: the CLI writes the line to stderr and exits non-zero, and the SDK
    // wraps that in a message of its own (EO-93).
    let client = client();
    let resume = |error: &'static str| {
        claude(&client, refusing(error))
            .resume("thr-gone", "carry on", &in_wt())
            .expect("a turn")
    };
    let lost = thrown_by(&resume(LOST)).await;
    let other = thrown_by(&resume(OVERLOADED)).await;
    lost_thread("claude", &lost, &other)
}

async fn claude_thread_forking() -> Value {
    // The SDK's fork: `resume` with `forkSession`, the copy's id said in `init`.
    let client = client();
    let (run, calls) = scripted(vec![
        sdk::init(json!({ "session_id": "sess-fork" })),
        sdk::says("reviewed"),
        sdk::result(json!({ "result": "reviewed", "session_id": "sess-fork" })),
    ]);
    let (forked, events) = fork_read(
        claude(&client, run)
            .fork("thr-persisted", "review the run", &in_wt())
            .await,
    )
    .await;
    settle().await;
    let (missing, _) = fork_read(
        claude(&client, refusing(LOST))
            .fork("thr-gone", "review the run", &in_wt())
            .await,
    )
    .await;
    let (other, _) = fork_read(
        claude(&client, refusing(OVERLOADED))
            .fork("thr-gone", "review the run", &in_wt())
            .await,
    )
    .await;
    fork_observed(
        json!({
            "threadId": option(&calls, 0, "resume"),
            "copied": option(&calls, 0, "forkSession") == true,
            "cwd": option(&calls, 0, "cwd"),
            "message": first_said(&calls, 0),
        }),
        &forked,
        &events,
        &missing,
        &other,
    )
}

async fn claude_non_fatal_warning() -> Value {
    // The SDK's notices are `system` messages other than `init`, and its sign-in status: neither
    // ends the run (EO-369).
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            json!({ "type": "system", "subtype": "status", "status": "compacting", "session_id": "sess-1" }),
            json!({ "type": "auth_status", "isAuthenticating": false, "output": ["Model metadata not found."], "session_id": "sess-1" }),
            sdk::says("All done."),
            sdk::result(json!({ "result": "All done." })),
        ],
        json!({}),
    )
    .await;
    json!({ "outcome": outcome_of(&events) })
}

async fn claude_interrupt() -> Value {
    // The SDK ends an interrupted turn with an `error_during_execution` result carrying the usage,
    // but only once `interrupt()` has been asked of the query.
    let reached = Rc::new(Cell::new(false));
    let seen_reach = Rc::clone(&reached);
    let (run, _) = sdk_query(move |mut query, call| {
        let reached = Rc::clone(&seen_reach);
        Box::pin(async move {
            query.say(sdk::init(json!({})));
            query.say(sdk::says("I'll ask first."));
            query.interrupted().await;
            reached.set(true);
            query.say(sdk::result(
                json!({ "subtype": "error_during_execution", "is_error": true }),
            ));
            query.end(None);
            listen(&mut query, &call).await;
        })
    });
    let client = client();
    let turn = claude(&client, run)
        .start(&start_opts(json!({})))
        .expect("a turn");
    let mut seen = Vec::new();
    while let Some(Ok(event)) = turn.next_event().await {
        let output = event["type"] == "output";
        seen.push(event);
        if output {
            turn.interrupt().await;
        }
    }
    let mut out = wind_down(&seen, "output");
    out.insert("interruptReachedTheTurn".into(), json!(reached.get()));
    Value::Object(out)
}

/// Reads a turn to its end, steering it with `message` once it names its thread.
async fn steered(turn: &HostTurn, message: &'static str) -> (Vec<Value>, Option<bool>) {
    let mut seen = Vec::new();
    let mut steering = None;
    while let Some(Ok(event)) = turn.next_event().await {
        if event["type"] == "thread_started" && steering.is_none() {
            let turn = turn.clone();
            steering = Some(tokio::task::spawn_local(async move {
                turn.steer(message, None).await
            }));
        }
        seen.push(event);
    }
    let accepted = match steering {
        Some(steering) => steering.await.ok(),
        None => None,
    };
    (seen, accepted)
}

async fn claude_steering() -> Value {
    // The SDK reads the prompt on a track of its own while yielding the CLI's messages; this turn
    // answers only once a second message — the steered one — has been written into it.
    let (run, calls) = sdk_query(|mut query, call| {
        Box::pin(async move {
            query.say(sdk::init(json!({})));
            while call.borrow().said.len() < 2 {
                match query.next_input().await {
                    Some(QueryInput::Message(message)) => call.borrow_mut().said.push(message),
                    _ => break,
                }
            }
            query.say(sdk::says("pineapple"));
            query.say(sdk::result(json!({ "result": "pineapple" })));
            query.end(None);
            listen(&mut query, &call).await;
        })
    });
    let client = client();
    let turn = claude(&client, run)
        .start(&start_opts(json!({})))
        .expect("a turn");
    let (seen, accepted) = steered(&turn, "The word is pineapple.").await;
    let delivered = calls
        .borrow()
        .first()
        .and_then(|call| call.borrow().said.get(1).map(text_of))
        .unwrap_or(Value::Null);
    json!({
        "accepted": accepted,
        "delivered": delivered,
        "outcome": outcome_of(&seen),
        "acceptedAfterTheTurn": turn.steer("Too late.", None).await,
    })
}

/// A file attached to a steer, as EO hands one over (`SCREENSHOT`).
fn screenshot() -> Value {
    json!([{ "id": "attachment-1", "kind": "image", "name": "screen.png", "mimeType": "image/png", "size": 8, "origin": "eo", "synchronizationState": "local" }])
}

async fn claude_steering_with_files() -> Value {
    // As `steering`, and held open until both steers have been written into the turn.
    let (run, calls) = sdk_query(|mut query, call| {
        Box::pin(async move {
            query.say(sdk::init(json!({})));
            while call.borrow().said.len() < 3 {
                match query.next_input().await {
                    Some(QueryInput::Message(message)) => call.borrow_mut().said.push(message),
                    _ => break,
                }
            }
            query.say(sdk::result(json!({ "result": "seen" })));
            query.end(None);
            listen(&mut query, &call).await;
        })
    });
    let client = client();
    let turn = claude(&client, run)
        .start(&start_opts(json!({})))
        .expect("a turn");
    let mut steering = None;
    while let Some(Ok(event)) = turn.next_event().await {
        if event["type"] == "thread_started" && steering.is_none() {
            let (words, files) = (turn.clone(), turn.clone());
            steering = Some(tokio::task::spawn_local(async move {
                let words = words.steer("The word is in the screenshot.", Some(screenshot()));
                let files = files.steer("", Some(screenshot()));
                tokio::join!(words, files)
            }));
        }
    }
    let (accepted, files_only_accepted) = match steering {
        Some(steering) => steering
            .await
            .map_or((None, None), |(words, files)| (Some(words), Some(files))),
        None => (None, None),
    };
    let said = |at: usize| {
        calls
            .borrow()
            .first()
            .and_then(|call| call.borrow().said.get(at).map(text_of))
            .unwrap_or(Value::Null)
    };
    json!({ "accepted": accepted, "delivered": said(1), "filesOnlyAccepted": files_only_accepted, "filesOnlyDelivered": said(2) })
}

async fn claude_instructions() -> Value {
    // Claude's slot is the SDK's `systemPrompt`, where a string replaces the preset. A resumed
    // session keeps the one it was started with, so `resume()` names none.
    let client = client();
    let (started, started_calls) = scripted(vec![
        sdk::init(json!({})),
        sdk::says("done"),
        sdk::result(json!({})),
    ]);
    events_of(
        &claude(&client, started)
            .start(&start_opts(json!({})))
            .expect("a turn"),
    )
    .await;
    let (resumed, resumed_calls) = scripted(vec![
        sdk::says("continued"),
        sdk::result(json!({ "result": "continued" })),
    ]);
    events_of(
        &claude(&client, resumed)
            .resume("thr-persisted", "the human replied", &in_wt())
            .expect("a turn"),
    )
    .await;
    settle().await;
    json!({
        "asTheSystemPrompt": option(&started_calls, 0, "systemPrompt"),
        "firstUserTurn": first_said(&started_calls, 0),
        "sentAgainOnResume": !option(&resumed_calls, 0, "systemPrompt").is_null(),
        "resumedUserTurn": first_said(&resumed_calls, 0),
    })
}

async fn claude_quota_reading() -> Value {
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::rate_limit(json!({ "status": "allowed", "rateLimitType": "five_hour", "utilization": 23, "resetsAt": RESETS_AT })),
            sdk::says("done"),
            sdk::rate_limit(json!({ "status": "rejected", "rateLimitType": "five_hour", "utilization": 100, "resetsAt": RESETS_AT })),
            sdk::result(json!({})),
        ],
        json!({}),
    )
    .await;
    quota_readings("claude", &events)
}

async fn claude_mcp_startup() -> Value {
    server_reports(
        &claude_turn(
            vec![
                sdk::init(json!({ "mcp_servers": [{ "name": "eo", "status": "connected" }, { "name": "plugin:eo-attachments:github", "status": "failed" }] })),
                sdk::says("done"),
                sdk::result(json!({})),
            ],
            json!({}),
        )
        .await,
    )
}

async fn claude_search_interception() -> Value {
    // A CLI that announces a call, runs EO's hook before the tool, and carries on — the order the
    // real one uses (EO-168). The nudge is the core's seam, asked by the client for the host.
    let (run, _) = sdk_query(|mut query, call| {
        Box::pin(async move {
            query.say(sdk::init(json!({})));
            query.say(sdk::calls("call-1", "Bash", json!({ "command": SEARCH })));
            let _ = query
                .hook(
                    0,
                    json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": SEARCH }, "tool_use_id": "call-1", "session_id": "sess-1", "transcript_path": "/tmp/t.jsonl", "cwd": "/tmp/wt" }),
                    None,
                )
                .await;
            query.say(sdk::answers("call-1", ""));
            query.say(sdk::says("done"));
            query.say(sdk::result(json!({})));
            query.end(None);
            listen(&mut query, &call).await;
        })
    });
    let client = client();
    let provider = client.register_claude(ClaudeOptions {
        run_query: Some(run),
        search_nudge: Some(Rc::new(AlwaysNudge)),
        ..ClaudeOptions::default()
    });
    let turn = provider
        .start(&start_opts(json!({ "repositoryMcp": repository_mcp() })))
        .expect("a turn");
    interception(&events_of(&turn).await)
}

async fn claude_optional_answer_fields() -> Value {
    // The SDK's structured output follows the schema as written, so the field is simply absent.
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::result(json!({ "structured_output": { "verdict": "approve" } })),
        ],
        json!({ "outputSchema": schema(OPTIONAL_NOTE_SCHEMA) }),
    )
    .await;
    json!({ "outcome": outcome_of(&events) })
}

async fn claude_cost() -> Value {
    cost(
        &claude_turn(
            vec![
                sdk::init(json!({})),
                sdk::says("done"),
                sdk::result(json!({ "total_cost_usd": 0.0234 })),
            ],
            json!({}),
        )
        .await,
    )
}

async fn claude_streaming_words() -> Value {
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::stream(json!({ "type": "message_start", "message": {} })),
            sdk::stream(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
            sdk::stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "All " } })),
            sdk::stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "done." } })),
            sdk::stream(json!({ "type": "content_block_stop", "index": 0 })),
            sdk::says("All done."),
            sdk::result(json!({ "result": "All done." })),
        ],
        json!({ "streamDeltas": true }),
    )
    .await;
    streamed(&events)
}

async fn claude_reasoning() -> Value {
    // Asked through `thinking.display: "summarized"`.
    async fn asked(show: Option<bool>) -> bool {
        let client = client();
        let (run, calls) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
        let extra = show.map_or_else(|| json!({}), |show| json!({ "showReasoning": show }));
        events_of(
            &claude(&client, run)
                .start(&start_opts(extra))
                .expect("a turn"),
        )
        .await;
        option(&calls, 0, "thinking")["display"] == "summarized"
    }
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::stream(json!({ "type": "message_start", "message": {} })),
            sdk::stream(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } })),
            sdk::stream(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "Checking the board first." } })),
            sdk::stream(json!({ "type": "content_block_stop", "index": 0 })),
            json!({ "type": "assistant", "message": { "content": [{ "type": "thinking", "thinking": "Checking the board first.", "signature": "sig" }] }, "session_id": "sess-1" }),
            sdk::says("Done."),
            sdk::result(json!({ "result": "Done." })),
        ],
        json!({ "showReasoning": true, "streamDeltas": true }),
    )
    .await;
    let mut out = reasoned(&events);
    out.insert("shownAsked".into(), json!(asked(Some(true)).await));
    out.insert("hiddenAsked".into(), json!(asked(Some(false)).await));
    out.insert("defaultAsks".into(), json!(asked(None).await));
    Value::Object(out)
}

async fn claude_admin_bearer() -> Value {
    // Claude's delivery: the bearer in the CLI's environment, read off what the SDK was handed.
    let leases = Rc::new(Leases::default());
    let client = client();
    let (run, calls) = scripted(vec![
        sdk::init(json!({})),
        sdk::says("done"),
        sdk::result(json!({})),
    ]);
    let provider = client.register_claude(ClaudeOptions {
        run_query: Some(run),
        enable_comment_tool: Some(false),
        admin: Some(leases.admin()),
        ..ClaudeOptions::default()
    });
    let started = leases
        .turn(&provider.start(&start_opts(json!({}))).expect("a turn"))
        .await;
    let resumed = leases
        .turn(
            &provider
                .resume("sess-1", "carry on", &in_wt())
                .expect("a turn"),
        )
        .await;
    let bearers = (0..2)
        .map(|at| option(&calls, at, "env")["EO_ADMIN_TOKEN"].clone())
        .collect();
    bearer_observation(bearers, &[started, resumed])
}

async fn claude_turn_directory() -> Value {
    let leases = Rc::new(Leases::default());
    let client = client();
    let (run, calls) = scripted(vec![
        sdk::init(json!({})),
        sdk::says("done"),
        sdk::result(json!({})),
    ]);
    let provider = client.register_claude(ClaudeOptions {
        run_query: Some(run),
        enable_comment_tool: Some(false),
        admin: Some(leases.admin()),
        ..ClaudeOptions::default()
    });
    events_of(
        &provider
            .start(&start_opts(json!({ "cwd": "/tmp/wt-start" })))
            .expect("a turn"),
    )
    .await;
    events_of(
        &provider
            .resume(
                "sess-1",
                "carry on",
                &TurnOptions::of(json!({ "cwd": "/tmp/wt-resume" })),
            )
            .expect("a turn"),
    )
    .await;
    let leased: Vec<Value> = (0..2)
        .map(|at| leases.leased_for(&option(&calls, at, "env")["EO_ADMIN_TOKEN"]))
        .collect();
    json!({ "launchedWithBearerLeasedFor": leased })
}

async fn claude_work_in_progress() -> Value {
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::tool_progress(),
            sdk::says("done"),
            sdk::result(json!({ "result": "done" })),
        ],
        json!({}),
    )
    .await;
    json!({ "heartbeat": events.iter().any(|event| event["type"] == "heartbeat"), "outcome": outcome_of(&events) })
}

async fn claude_tool_running() -> Value {
    running_tool_seen(
        &claude_turn(
            vec![
                sdk::init(json!({})),
                sdk::calls("call-1", "Bash", json!({ "command": "pnpm test" })),
                sdk::tool_progress(),
                sdk::answers("call-1", "ok"),
                sdk::says("done"),
                sdk::result(json!({ "result": "done" })),
            ],
            json!({}),
        )
        .await,
    )
}

async fn claude_compaction() -> Value {
    let events = claude_turn(
        vec![
            sdk::init(json!({})),
            json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "auto", "pre_tokens": 180_000 }, "uuid": "u-1", "session_id": "sess-1" }),
            sdk::says("done"),
            sdk::result(json!({ "result": "done" })),
        ],
        json!({}),
    )
    .await;
    json!({
        "compactions": events.iter().filter(|event| event["type"] == "compacted").count(),
        "outcome": outcome_of(&events),
    })
}

async fn claude_budget() -> Value {
    // The CLI holds the cap itself.
    let client = client();
    let (run, calls) = scripted(vec![
        sdk::init(json!({})),
        sdk::says("Working on it."),
        sdk::result(
            json!({ "subtype": "error_max_budget_usd", "is_error": true, "total_cost_usd": 0.61, "usage": { "input_tokens": 90_000, "output_tokens": 4_000 } }),
        ),
    ]);
    let events = events_of(
        &claude(&client, run)
            .start(&start_opts(json!({ "budgetCents": 50 })))
            .expect("a turn"),
    )
    .await;
    budget_held(
        option(&calls, 0, "maxBudgetUsd").as_f64() == Some(0.5),
        &events,
    )
}

async fn claude_retry() -> Value {
    retry_announced(
        &claude_turn(
            vec![
                sdk::init(json!({})),
                json!({ "type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10, "retry_delay_ms": 2_000, "error_status": 529, "error": "overloaded", "uuid": "u-1", "session_id": "sess-1" }),
                sdk::says("done"),
                sdk::result(json!({ "result": "done" })),
            ],
            json!({}),
        )
        .await,
    )
}

async fn claude_unread_turn() -> Value {
    // A steer is what builds a Claude turn before it is read, and so what mints its bearer; the
    // cancel then comes before anybody reads it.
    let leases = Rc::new(Leases::default());
    let client = client();
    let (run, _) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
    let provider = client.register_claude(ClaudeOptions {
        run_query: Some(run),
        enable_comment_tool: Some(false),
        admin: Some(leases.admin()),
        ..ClaudeOptions::default()
    });
    let controller = AbortController::new();
    let mut opts = start_opts(json!({}));
    opts.signal = Some(controller.signal());
    let turn = provider.start(&opts).expect("a turn");
    turn.steer("Before it began.", None).await;
    controller.abort();
    settle().await;
    json!({ "bearersHeld": leases.held() })
}

async fn claude_memory_off() -> Value {
    // Claude's switch is an environment variable (EO-468), read off what the SDK was handed.
    let off = |calls: &Calls, at: usize| {
        option(calls, at, "env")["CLAUDE_CODE_DISABLE_AUTO_MEMORY"] == "1"
    };
    let client = client();
    let (locked, locked_calls) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
    events_of(
        &claude(&client, Rc::clone(&locked))
            .start(&start_opts(json!({})))
            .expect("a turn"),
    )
    .await;
    events_of(
        &claude(&client, locked)
            .resume("sess-1", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    let (theirs, their_calls) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
    let provider = client.register_claude(ClaudeOptions {
        run_query: Some(theirs),
        enable_comment_tool: Some(false),
        config: Some(json!({ "inheritAmbientConfig": true })),
        ..ClaudeOptions::default()
    });
    events_of(&provider.start(&start_opts(json!({}))).expect("a turn")).await;
    json!({ "started": off(&locked_calls, 0), "resumed": off(&locked_calls, 1), "onTheirOwnSetup": off(&their_calls, 0) })
}

/// A result whose figures are the conversation's running total, as the CLI restores a resumed
/// session's cost state.
fn total_so_far(input: u64, output: u64, usd: f64, session: &str) -> Value {
    sdk::result(json!({
        "session_id": session,
        "total_cost_usd": usd,
        "modelUsage": { "claude-opus": { "inputTokens": input, "outputTokens": output, "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0 } },
    }))
}

async fn claude_resumed_usage() -> Value {
    let first = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::says("done"),
            total_so_far(1_000_000, 100_000, 10.0, "sess-1"),
        ],
        json!({}),
    )
    .await;
    let client = client();
    let (run, _) = scripted(vec![
        sdk::says("done again"),
        total_so_far(1_300_000, 120_000, 13.0, "sess-1"),
    ]);
    let second = events_of(
        &claude(&client, run)
            .resume("sess-1", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    recorded_on_thread(&first, &second)
}

async fn claude_fork_usage() -> Value {
    // A fork resumes the session into a copy, and its result is read as a resumed run's is.
    let first = claude_turn(
        vec![
            sdk::init(json!({})),
            sdk::says("done"),
            total_so_far(1_000_000, 100_000, 10.0, "sess-1"),
        ],
        json!({}),
    )
    .await;
    let client = client();
    let (run, _) = scripted(vec![
        sdk::init(json!({ "session_id": "sess-fork" })),
        sdk::says("reviewed"),
        total_so_far(1_300_000, 120_000, 13.0, "sess-fork"),
    ]);
    let (_, forked) = fork_read(
        claude(&client, run)
            .fork("sess-1", "review the run", &in_wt())
            .await,
    )
    .await;
    recorded_on_thread(&first, &forked)
}

async fn claude_absent_hooks() -> Value {
    // The project setting source is where `.claude/settings.json`, and its hooks, come from.
    let loads = |calls: &Calls| json!({ "loadsTheRepositorysSettings": option(calls, 0, "settingSources").as_array().is_some_and(|sources| sources.contains(&json!("project"))) });
    let client = client();
    let (started, started_calls) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
    events_of(
        &claude(&client, started)
            .start(&start_opts(json!({})))
            .expect("a turn"),
    )
    .await;
    let (resumed, resumed_calls) = scripted(vec![sdk::init(json!({})), sdk::result(json!({}))]);
    events_of(
        &claude(&client, resumed)
            .resume("sess-1", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    json!({ "started": loads(&started_calls), "resumed": loads(&resumed_calls) })
}

// ── Codex: `codex app-server`, a stand-in the host runs ─────────────

const STUB_EXECUTABLE: &str = "/opt/eo/runtimes/codex/bin/codex";

/// What the host reported of the stand-in: every launch, and every message it was sent.
#[derive(Default, Clone)]
struct Fake {
    launches: Rc<RefCell<Vec<Value>>>,
    sent: Rc<RefCell<Vec<Value>>>,
}

impl Fake {
    /// The params of the first request EO made for `method`.
    fn params_of(&self, method: &str) -> Value {
        self.sent
            .borrow()
            .iter()
            .find(|message| message["method"] == method)
            .map_or(Value::Null, |message| message["params"].clone())
    }
    fn launch(&self, at: usize) -> Value {
        self.launches
            .borrow()
            .get(at)
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// A Codex adapter whose app-server is `fakeCodexAppServer.mjs` playing `scenario`.
fn codex_over(
    client: &ProviderHostClient,
    scenario: Value,
    options: CodexOptions,
) -> (CodexProvider, Fake) {
    let fake = Fake::default();
    let (launches, sent) = (Rc::clone(&fake.launches), Rc::clone(&fake.sent));
    let seen: ReportFn = Rc::new(move |line: &Value| match line["t"].as_str() {
        Some("appServerLaunch") => launches.borrow_mut().push(line.clone()),
        Some("appServerSent") => {
            if let Ok(message) =
                serde_json::from_str::<Value>(line["line"].as_str().unwrap_or_default())
            {
                sent.borrow_mut().push(message);
            }
        }
        _ => {}
    });
    let stand_in = StandIn {
        node: node(),
        program: repo_root()
            .join("apps/desktop/src/main/testing/fakeCodexAppServer.mjs")
            .to_string_lossy()
            .into_owned(),
        scenario: scenario.to_string(),
        unkillable: false,
        seen,
    };
    let mut options = options;
    if options.executable_path.is_none() {
        options.executable_path = Some(STUB_EXECUTABLE.into());
    }
    options.stand_in = Some(Rc::new(move || Some(stand_in.clone())));
    options.shutdown_grace_ms = Some(200);
    options.kill_grace_ms = Some(100);
    (client.register_codex(options), fake)
}

async fn codex_turn(notes: Vec<Value>, extra: Value, options: CodexOptions) -> Vec<Value> {
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "after": { "turn/start": notes } }),
        options,
    );
    events_of(&provider.start(&start_opts(extra)).expect("a turn")).await
}

/// The app-server's notifications, in its own shapes (`note` in fakeCodexAppServer.ts).
mod note {
    use serde_json::{Value, json};

    pub fn turn_started_on(turn: &str, thread: &str) -> Value {
        json!({ "method": "turn/started", "params": { "threadId": thread, "turn": { "id": turn, "rootTurnId": turn, "items": [], "status": "inProgress", "error": null } } })
    }
    pub fn turn_started() -> Value {
        turn_started_on("turn-1", "thr-fake")
    }
    pub fn item_on(item: Value, turn: &str, thread: &str) -> Value {
        json!({ "method": "item/completed", "params": { "item": item, "threadId": thread, "turnId": turn, "completedAtMs": 0 } })
    }
    pub fn item(item: Value) -> Value {
        item_on(item, "turn-1", "thr-fake")
    }
    pub fn agent_message_on(text: &str, id: &str, turn: &str, thread: &str) -> Value {
        item_on(
            json!({ "type": "agentMessage", "id": id, "text": text, "phase": "final_answer", "memoryCitation": null, "delivery": null, "questions": null }),
            turn,
            thread,
        )
    }
    pub fn agent_message(text: &str) -> Value {
        agent_message_on(text, "msg-1", "turn-1", "thr-fake")
    }
    pub fn agent_message_delta(delta: &str) -> Value {
        json!({ "method": "item/agentMessage/delta", "params": { "threadId": "thr-fake", "turnId": "turn-1", "itemId": "msg-1", "delta": delta } })
    }
    pub fn reasoning_delta(delta: &str) -> Value {
        json!({ "method": "item/reasoning/summaryTextDelta", "params": { "threadId": "thr-fake", "turnId": "turn-1", "itemId": "rs-1", "delta": delta, "summaryIndex": 0 } })
    }
    pub fn reasoning(summary: &[&str]) -> Value {
        item(json!({ "type": "reasoning", "id": "rs-1", "summary": summary, "content": [] }))
    }
    fn breakdown((input, cached, output): (u64, u64, u64)) -> Value {
        json!({ "totalTokens": input + output, "inputTokens": input, "cachedInputTokens": cached, "cacheWriteInputTokens": 0, "outputTokens": output, "reasoningOutputTokens": 0 })
    }
    /// The thread's running total, and what the response it follows used (`last`).
    pub fn token_usage_on(
        total: (u64, u64, u64),
        turn: &str,
        thread: &str,
        last: (u64, u64, u64),
    ) -> Value {
        json!({ "method": "thread/tokenUsage/updated", "params": { "threadId": thread, "turnId": turn, "tokenUsage": { "total": breakdown(total), "last": breakdown(last), "modelContextWindow": 258_400 } } })
    }
    pub fn token_usage(input: u64, output: u64) -> Value {
        token_usage_on((input, 0, output), "turn-1", "thr-fake", (input, 0, output))
    }
    pub fn turn_completed_on(status: &str, error: Option<&str>, turn: &str, thread: &str) -> Value {
        json!({ "method": "turn/completed", "params": { "threadId": thread, "turn": {
            "id": turn, "rootTurnId": turn, "items": [], "status": status,
            "error": error.map(|message| json!({ "message": message, "codexErrorInfo": null, "additionalDetails": null })),
            "startedAt": 0, "completedAt": 0, "durationMs": 0,
        } } })
    }
    pub fn turn_completed() -> Value {
        turn_completed_on("completed", None, "turn-1", "thr-fake")
    }
    pub fn rate_limits(used_percent: u64, resets_at: u64) -> Value {
        json!({ "method": "account/rateLimits/updated", "params": { "rateLimits": {
            "limitId": "codex", "limitName": null, "normalModelSlug": null,
            "primary": { "usedPercent": used_percent, "windowDurationMins": 300, "resetsAt": resets_at },
            "secondary": null, "credits": null, "individualLimit": null, "spendControlReached": null, "planType": "plus", "rateLimitReachedType": null,
        } } })
    }
    pub fn mcp_startup(name: &str, status: &str, error: Option<&str>) -> Value {
        json!({ "method": "mcpServer/startupStatus/updated", "params": { "threadId": "thr-fake", "name": name, "status": status, "error": error, "failureReason": null } })
    }
    pub fn error(message: &str, will_retry: bool) -> Value {
        json!({ "method": "error", "params": { "error": { "message": message, "codexErrorInfo": "other", "additionalDetails": null }, "willRetry": will_retry, "threadId": "thr-fake", "turnId": "turn-1" } })
    }
    pub fn warning(message: &str) -> Value {
        json!({ "method": "warning", "params": { "threadId": "thr-fake", "message": message } })
    }
    pub fn config_warning(summary: &str) -> Value {
        json!({ "method": "configWarning", "params": { "summary": summary, "details": null } })
    }
}

/// A turn on a resumed thread, said in that thread's name.
fn persisted_turn(text: &str) -> Vec<Value> {
    vec![
        note::turn_started_on("turn-1", "thr-persisted"),
        note::agent_message_on(text, "m", "turn-1", "thr-persisted"),
        note::turn_completed_on("completed", None, "turn-1", "thr-persisted"),
    ]
}

/// An attached server, as the catalogue holds one.
fn catalogue_server(name: &str) -> Value {
    json!({
        "id": format!("srv-{name}"),
        "name": name,
        "description": "",
        "config": { "transport": "stdio", "command": format!("/usr/bin/{name}-mcp"), "args": ["stdio"] },
        "envNames": [],
        "enabled": true,
        "createdAt": 1_700_000_000_000_u64,
        "updatedAt": 1_700_000_000_000_u64,
        "archivedAt": null,
        "connector": null,
    })
}

fn codex_proofs() -> Proofs {
    Proofs::from([
        ("start", proof!(codex_start())),
        ("resume", proof!(codex_resume())),
        ("lost thread", proof!(codex_lost_thread())),
        ("thread forking", proof!(codex_thread_forking())),
        ("non-fatal warning", proof!(codex_non_fatal_warning())),
        (
            "interrupt with usage on escalation",
            proof!(codex_interrupt()),
        ),
        ("steering", proof!(codex_steering())),
        ("steering with files", proof!(codex_steering_with_files())),
        (
            "instructions outside the user turn",
            proof!(codex_instructions()),
        ),
        ("quota reading", proof!(codex_quota_reading())),
        ("MCP startup status", proof!(codex_mcp_startup())),
        ("search interception", proof!(codex_search_interception())),
        (
            "optional answer fields",
            proof!(codex_optional_answer_fields()),
        ),
        ("cost reported", proof!(codex_cost())),
        ("streaming words", proof!(codex_streaming_words())),
        ("reasoning on request", proof!(codex_reasoning())),
        ("admin bearer per turn", proof!(codex_admin_bearer())),
        (
            "uploading files from the turn's directory",
            proof!(codex_turn_directory()),
        ),
        ("work in progress", proof!(codex_work_in_progress())),
        ("a tool known to be running", proof!(codex_tool_running())),
        ("compaction reported", proof!(codex_compaction())),
        ("a turn held to its budget", proof!(codex_budget())),
        ("a retry announced", proof!(codex_retry())),
        ("unread turn", proof!(codex_unread_turn())),
        ("backend memory off", proof!(codex_memory_off())),
        ("a resumed run's own usage", proof!(codex_resumed_usage())),
        ("a fork's own usage", proof!(codex_fork_usage())),
    ])
}

async fn codex_start() -> Value {
    let events = codex_turn(
        vec![
            note::turn_started(),
            note::agent_message(r#"{"verdict":"approve"}"#),
            note::token_usage(100, 9),
            note::turn_completed(),
        ],
        json!({ "outputSchema": schema(VERDICT_SCHEMA) }),
        CodexOptions::default(),
    )
    .await;
    json!({
        "events": types(&events),
        "threadNamed": events.first().is_some_and(|first| first["type"] == "thread_started" && first["threadId"] == "thr-fake"),
        "outcome": outcome_of(&events),
    })
}

async fn codex_resume() -> Value {
    let client = client();
    let (provider, fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": persisted_turn("continued") } }),
        CodexOptions::default(),
    );
    let events = events_of(
        &provider
            .resume("thr-persisted", "the human replied", &in_wt())
            .expect("a turn"),
    )
    .await;
    let resumed = fake.params_of("thread/resume");
    json!({
        "asked": { "threadId": resumed["threadId"], "cwd": resumed["cwd"], "message": fake.params_of("turn/start")["input"][0]["text"] },
        "outcome": outcome_of(&events),
    })
}

async fn codex_lost_thread() -> Value {
    let client = client();
    let resume = |code: i64, message: &str| {
        let (provider, _) = codex_over(
            &client,
            json!({ "replies": { "thread/resume": { "error": { "code": code, "message": message } } } }),
            CodexOptions::default(),
        );
        provider
            .resume("thr-gone", "carry on", &in_wt())
            .expect("a turn")
    };
    let lost = thrown_by(&resume(-32600, "no rollout found for thread id thr-gone")).await;
    let other = thrown_by(&resume(-32603, "database is locked")).await;
    lost_thread("codex", &lost, &other)
}

async fn codex_thread_forking() -> Value {
    // The app-server's fork: `thread/fork`, answered with the copy's id, and the turn started on
    // the copy; in prediction mode (EO-732) the original is first loaded with `thread/resume`.
    let client = client();
    let (provider, fake) = codex_over(
        &client,
        json!({ "forkId": "thr-fork", "after": { "turn/start": [
            note::turn_started_on("turn-1", "thr-fork"),
            note::agent_message_on("reviewed", "m", "turn-1", "thr-fork"),
            note::turn_completed_on("completed", None, "turn-1", "thr-fork"),
        ] } }),
        CodexOptions::default(),
    );
    let (forked, events) = fork_read(
        provider
            .fork("thr-persisted", "review the run", &in_wt())
            .await,
    )
    .await;
    let refused = |code: i64, message: &str| {
        codex_over(
            &client,
            json!({ "replies": { "thread/fork": { "error": { "code": code, "message": message } } } }),
            CodexOptions::default(),
        )
        .0
    };
    let (missing, _) = fork_read(
        refused(-32600, "no rollout found for thread id thr-gone")
            .fork("thr-gone", "review the run", &in_wt())
            .await,
    )
    .await;
    let (other, _) = fork_read(
        refused(-32603, "database is locked")
            .fork("thr-gone", "review the run", &in_wt())
            .await,
    )
    .await;
    let asked = fake.params_of("thread/fork");
    let started = fake.params_of("turn/start");
    fork_observed(
        json!({
            "threadId": asked["threadId"],
            "copied": asked["experimentalPredictionMode"] == true && started["threadId"] == "thr-fork",
            "cwd": fake.params_of("thread/resume")["cwd"],
            "message": started["input"][0]["text"],
        }),
        &forked,
        &events,
        &missing,
        &other,
    )
}

async fn codex_non_fatal_warning() -> Value {
    // Both of the app-server's warnings (EO-369): one about the configuration, before there is a
    // turn, and one during it.
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "after": {
            "initialize": [note::config_warning("Your configuration includes requirements managed by your organization.")],
            "turn/start": [note::turn_started(), note::warning("Model metadata not found."), note::agent_message("All done."), note::turn_completed()],
        } }),
        CodexOptions::default(),
    );
    json!({ "outcome": outcome_of(&events_of(&provider.start(&start_opts(json!({}))).expect("a turn")).await) })
}

async fn codex_interrupt() -> Value {
    // The turn ends `interrupted` only in answer to `turn/interrupt`.
    let client = client();
    let (provider, fake) = codex_over(
        &client,
        json!({ "after": {
            "turn/start": [note::turn_started(), note::agent_message("I'll ask first."), note::token_usage_on((13_656, 11_776, 145), "turn-1", "thr-fake", (13_656, 11_776, 145))],
            "turn/interrupt": [note::turn_completed_on("interrupted", None, "turn-1", "thr-fake")],
        } }),
        CodexOptions::default(),
    );
    let turn = provider.start(&start_opts(json!({}))).expect("a turn");
    let mut seen = Vec::new();
    while let Some(Ok(event)) = turn.next_event().await {
        let output = event["type"] == "output";
        seen.push(event);
        if output {
            turn.interrupt().await;
        }
    }
    // Codex goes on to name the turn's last message as a result after the error; past an
    // escalation the supervisor reads only the accounting, so the wind-down stops at the error.
    let mut out = wind_down(&seen, "output");
    out.insert(
        "interruptReachedTheTurn".into(),
        json!(!fake.params_of("turn/interrupt").is_null()),
    );
    Value::Object(out)
}

async fn codex_steering() -> Value {
    // What the real binary does with a steer: the message joins the running turn, which finishes
    // on an answer to it.
    let client = client();
    let (provider, fake) = codex_over(
        &client,
        json!({ "after": {
            "turn/start": [note::turn_started()],
            "turn/steer": [note::agent_message("pineapple"), note::token_usage(27_452, 114), note::turn_completed()],
        } }),
        CodexOptions::default(),
    );
    let turn = provider.start(&start_opts(json!({}))).expect("a turn");
    let (seen, accepted) = steered(&turn, "The word is pineapple.").await;
    json!({
        "accepted": accepted,
        "delivered": fake.params_of("turn/steer")["input"][0]["text"],
        "outcome": outcome_of(&seen),
        "acceptedAfterTheTurn": turn.steer("Too late.", None).await,
    })
}

async fn codex_steering_with_files() -> Value {
    // One turn per message: the stand-in answers a steer by finishing the turn, as the real
    // binary does once it has answered.
    async fn steered_with_files(message: &str) -> (Option<bool>, Value) {
        let client = client();
        let (provider, fake) = codex_over(
            &client,
            json!({ "after": { "turn/start": [note::turn_started()], "turn/steer": [note::agent_message("seen"), note::turn_completed()] } }),
            CodexOptions::default(),
        );
        let turn = provider.start(&start_opts(json!({}))).expect("a turn");
        let mut steering = None;
        while let Some(Ok(event)) = turn.next_event().await {
            if event["type"] == "thread_started" && steering.is_none() {
                let (turn, message) = (turn.clone(), message.to_owned());
                steering = Some(tokio::task::spawn_local(async move {
                    turn.steer(&message, Some(screenshot())).await
                }));
            }
        }
        let accepted = match steering {
            Some(steering) => steering.await.ok(),
            None => None,
        };
        (
            accepted,
            fake.params_of("turn/steer")["input"][0]["text"].clone(),
        )
    }
    let (accepted, delivered) = steered_with_files("The word is in the screenshot.").await;
    let (files_only_accepted, files_only_delivered) = steered_with_files("").await;
    json!({ "accepted": accepted, "delivered": delivered, "filesOnlyAccepted": files_only_accepted, "filesOnlyDelivered": files_only_delivered })
}

async fn codex_instructions() -> Value {
    // Codex's slot is `baseInstructions` on `thread/start`, which replaces the CLI's built-in
    // prompt (EO-385). The app-server keeps them with the thread, so `thread/resume` is sent none
    // — and none under the other name it would take them by either.
    let client = client();
    let (started, started_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("done"), note::turn_completed()] } }),
        CodexOptions::default(),
    );
    events_of(&started.start(&start_opts(json!({}))).expect("a turn")).await;
    let (resumed, resumed_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": persisted_turn("continued") } }),
        CodexOptions::default(),
    );
    events_of(
        &resumed
            .resume("thr-persisted", "the human replied", &in_wt())
            .expect("a turn"),
    )
    .await;
    let said = |fake: &Fake| {
        let input = fake.params_of("turn/start")["input"].clone();
        input.as_array().map_or(Value::Null, |parts| {
            json!(
                parts
                    .iter()
                    .map(|part| part["text"].as_str().unwrap_or_default())
                    .collect::<String>()
            )
        })
    };
    let reopened = resumed_fake.params_of("thread/resume");
    json!({
        "asTheSystemPrompt": started_fake.params_of("thread/start")["baseInstructions"],
        "firstUserTurn": said(&started_fake),
        "sentAgainOnResume": !reopened["baseInstructions"].is_null() || !reopened["developerInstructions"].is_null(),
        "resumedUserTurn": said(&resumed_fake),
    })
}

async fn codex_quota_reading() -> Value {
    let events = codex_turn(
        vec![
            note::turn_started(),
            note::rate_limits(23, RESETS_AT),
            note::agent_message("done"),
            note::rate_limits(100, RESETS_AT),
            note::token_usage(10, 2),
            note::turn_completed(),
        ],
        json!({}),
        CodexOptions::default(),
    )
    .await;
    quota_readings("codex", &events)
}

async fn codex_mcp_startup() -> Value {
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "after": {
            "thread/start": [
                note::mcp_startup("eo", "starting", None),
                note::mcp_startup("github", "starting", None),
                note::mcp_startup("github", "failed", Some("No such file or directory (os error 2)")),
                note::mcp_startup("eo", "ready", None),
            ],
            "turn/start": [note::turn_started(), note::agent_message("done"), note::turn_completed()],
        } }),
        CodexOptions {
            eo_mcp: Some(json!({ "serverPath": "/app/eoServer.mjs" })),
            attached_servers: Some(json!([catalogue_server("github")])),
            ..CodexOptions::default()
        },
    );
    server_reports(&events_of(&provider.start(&start_opts(json!({}))).expect("a turn")).await)
}

fn shell_call(id: &str) -> Value {
    note::item(
        json!({ "type": "commandExecution", "id": id, "command": SEARCH, "cwd": "/", "processId": null, "source": "agent", "commandActions": [], "aggregatedOutput": "", "exitCode": 0, "status": "completed", "durationMs": 1 }),
    )
}

async fn codex_search_interception() -> Value {
    // The stand-in runs EO's hook before the command completes, as the CLI does: it posts the
    // `PreToolUse` payload to the listener named in its environment (EO-379), and the host asks
    // the core's client for the nudge, spelled `repo/x` (EO-198).
    let events = codex_turn(
        vec![
            note::turn_started(),
            json!({ "fireHook": { "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": SEARCH }, "tool_use_id": "call-1" } }),
            shell_call("call-1"),
            note::agent_message("done"),
            note::turn_completed(),
        ],
        json!({ "repositoryMcp": repository_mcp() }),
        CodexOptions {
            search_nudge: Some(Rc::new(AlwaysNudge)),
            search_hook_command_path: Some("/opt/eo/hook.mjs".into()),
            search_hook_trust: Some(Rc::new(|_: &str, _: &str| {
                json!({ "key": "/<session-flags>/config.toml:pre_tool_use:0:0", "hash": "sha256:abc123" })
            })),
            ..CodexOptions::default()
        },
    )
    .await;
    interception(&events)
}

async fn codex_optional_answer_fields() -> Value {
    // OpenAI's strict schema requires every key, so the agent writes a null where it has nothing
    // to say and the adapter takes it back out (EO-376).
    let events = codex_turn(
        vec![
            note::turn_started(),
            note::agent_message(r#"{"verdict":"approve","note":null}"#),
            note::turn_completed(),
        ],
        json!({ "outputSchema": schema(OPTIONAL_NOTE_SCHEMA) }),
        CodexOptions::default(),
    )
    .await;
    json!({ "outcome": outcome_of(&events) })
}

async fn codex_cost() -> Value {
    cost(
        &codex_turn(
            vec![
                note::turn_started(),
                note::agent_message("done"),
                note::token_usage(13_654, 69),
                note::turn_completed(),
            ],
            json!({}),
            CodexOptions::default(),
        )
        .await,
    )
}

async fn codex_streaming_words() -> Value {
    streamed(
        &codex_turn(
            vec![
                note::turn_started(),
                note::agent_message_delta("All "),
                note::agent_message_delta("done."),
                note::agent_message("All done."),
                note::turn_completed(),
            ],
            json!({ "streamDeltas": true }),
            CodexOptions::default(),
        )
        .await,
    )
}

async fn codex_reasoning() -> Value {
    // Asked through `summary` on `turn/start`: `auto` to show it, `none` to hide it, and absent
    // from a turn that does not say.
    async fn asked(show: Option<bool>) -> bool {
        let client = client();
        let (provider, fake) = codex_over(
            &client,
            json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("ok"), note::turn_completed()] } }),
            CodexOptions::default(),
        );
        let extra = show.map_or_else(|| json!({}), |show| json!({ "showReasoning": show }));
        events_of(&provider.start(&start_opts(extra)).expect("a turn")).await;
        let summary = fake.params_of("turn/start")["summary"].clone();
        !summary.is_null() && summary != "none"
    }
    let events = codex_turn(
        vec![
            note::turn_started(),
            note::reasoning_delta("Checking the board first."),
            note::reasoning(&["Checking the board first."]),
            note::agent_message("Done."),
            note::turn_completed(),
        ],
        json!({ "showReasoning": true, "streamDeltas": true }),
        CodexOptions::default(),
    )
    .await;
    let mut out = reasoned(&events);
    out.insert("shownAsked".into(), json!(asked(Some(true)).await));
    out.insert("hiddenAsked".into(), json!(asked(Some(false)).await));
    out.insert("defaultAsks".into(), json!(asked(None).await));
    Value::Object(out)
}

async fn codex_admin_bearer() -> Value {
    // Codex's delivery: the bearer in the app-server's environment, read off each launch, and let
    // go once the process is over.
    let leases = Rc::new(Leases::default());
    let client = client();
    let options = || CodexOptions {
        admin: Some(leases.admin()),
        ..CodexOptions::default()
    };
    let (fresh, fresh_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("done"), note::turn_completed()] } }),
        options(),
    );
    let started = leases
        .turn(&fresh.start(&start_opts(json!({}))).expect("a turn"))
        .await;
    let (again, again_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": persisted_turn("continued") } }),
        options(),
    );
    let resumed = leases
        .turn(
            &again
                .resume("thr-persisted", "carry on", &in_wt())
                .expect("a turn"),
        )
        .await;
    let bearers = [fresh_fake.launch(0), again_fake.launch(0)]
        .iter()
        .map(|launch| launch["env"]["EO_ADMIN_TOKEN"].clone())
        .collect();
    bearer_observation(bearers, &[started, resumed])
}

async fn codex_turn_directory() -> Value {
    let leases = Rc::new(Leases::default());
    let client = client();
    let options = || CodexOptions {
        admin: Some(leases.admin()),
        ..CodexOptions::default()
    };
    let (fresh, fresh_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("done"), note::turn_completed()] } }),
        options(),
    );
    events_of(
        &fresh
            .start(&start_opts(json!({ "cwd": "/tmp/wt-start" })))
            .expect("a turn"),
    )
    .await;
    let (again, again_fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": persisted_turn("continued") } }),
        options(),
    );
    events_of(
        &again
            .resume(
                "thr-persisted",
                "carry on",
                &TurnOptions::of(json!({ "cwd": "/tmp/wt-resume" })),
            )
            .expect("a turn"),
    )
    .await;
    let leased: Vec<Value> = [fresh_fake.launch(0), again_fake.launch(0)]
        .iter()
        .map(|launch| leases.leased_for(&launch["env"]["EO_ADMIN_TOKEN"]))
        .collect();
    json!({ "launchedWithBearerLeasedFor": leased })
}

async fn codex_work_in_progress() -> Value {
    let events = codex_turn(
        vec![
            note::turn_started(),
            json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": "thr-fake", "turnId": "turn-1", "itemId": "cmd-1", "delta": "ok\n" } }),
            note::agent_message("done"),
            note::turn_completed(),
        ],
        json!({}),
        CodexOptions::default(),
    )
    .await;
    json!({ "heartbeat": events.iter().any(|event| event["type"] == "heartbeat"), "outcome": outcome_of(&events) })
}

async fn codex_tool_running() -> Value {
    let running = json!({ "type": "commandExecution", "id": "cmd-1", "command": "pnpm test", "cwd": "/", "processId": null, "source": "agent", "commandActions": [], "aggregatedOutput": null, "exitCode": null, "status": "inProgress", "durationMs": null });
    let done = merged(
        running.clone(),
        json!({ "aggregatedOutput": "ok", "exitCode": 0, "status": "completed", "durationMs": 1 }),
    );
    running_tool_seen(
        &codex_turn(
            vec![
                note::turn_started(),
                json!({ "method": "item/started", "params": { "item": running, "threadId": "thr-fake", "turnId": "turn-1" } }),
                json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": "thr-fake", "turnId": "turn-1", "itemId": "cmd-1", "delta": "running…\n" } }),
                note::item(done),
                note::agent_message("done"),
                note::turn_completed(),
            ],
            json!({}),
            CodexOptions::default(),
        )
        .await,
    )
}

async fn codex_compaction() -> Value {
    // Said both ways the app-server says it, as it does: still one compaction.
    let events = codex_turn(
        vec![
            note::turn_started(),
            json!({ "method": "thread/compacted", "params": { "threadId": "thr-fake", "turnId": "turn-1" } }),
            note::item(json!({ "type": "contextCompaction", "id": "compaction-1" })),
            note::agent_message("done"),
            note::turn_completed(),
        ],
        json!({}),
        CodexOptions::default(),
    )
    .await;
    json!({
        "compactions": events.iter().filter(|event| event["type"] == "compacted").count(),
        "outcome": outcome_of(&events),
    })
}

async fn codex_budget() -> Value {
    // The adapter watches the running spend and interrupts the turn.
    let client = client();
    let (provider, fake) = codex_over(
        &client,
        json!({ "after": { "turn/start": [note::turn_started(), note::token_usage(1_000_000, 100_000), note::agent_message("done"), note::turn_completed()] } }),
        CodexOptions::default(),
    );
    let events = events_of(
        &provider
            .start(&start_opts(json!({ "budgetCents": 50 })))
            .expect("a turn"),
    )
    .await;
    let interrupted = fake
        .sent
        .borrow()
        .iter()
        .any(|message| message["method"] == "turn/interrupt");
    budget_held(interrupted, &events)
}

async fn codex_retry() -> Value {
    retry_announced(
        &codex_turn(
            vec![
                note::turn_started(),
                note::error("Reconnecting... 1/5", true),
                note::agent_message("done"),
                note::turn_completed(),
            ],
            json!({}),
            CodexOptions::default(),
        )
        .await,
    )
}

async fn codex_unread_turn() -> Value {
    // A Codex turn mints its bearer only once it is read, so one cancelled first never held one.
    let leases = Rc::new(Leases::default());
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "after": { "turn/start": [note::turn_started(), note::turn_completed()] } }),
        CodexOptions {
            admin: Some(leases.admin()),
            ..CodexOptions::default()
        },
    );
    let controller = AbortController::new();
    let mut opts = start_opts(json!({}));
    opts.signal = Some(controller.signal());
    let _turn = provider.start(&opts).expect("a turn");
    controller.abort();
    settle().await;
    json!({ "bearersHeld": leases.held() })
}

async fn codex_memory_off() -> Value {
    // Codex's switches are configuration overrides on the app-server's command line (EO-468).
    const MEMORY_OFF: [&str; 3] = [
        "features.memories=false",
        "memories.generate_memories=false",
        "memories.use_memories=false",
    ];
    let off = |launch: &Value| {
        let args: Vec<&str> = launch["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        MEMORY_OFF.iter().all(|wanted| {
            args.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1] == *wanted)
        })
    };
    let turn = || json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("ok"), note::turn_completed()] } });
    let client = client();
    let (started, started_fake) = codex_over(&client, turn(), CodexOptions::default());
    events_of(&started.start(&start_opts(json!({}))).expect("a turn")).await;
    let (resumed, resumed_fake) = codex_over(&client, turn(), CodexOptions::default());
    events_of(
        &resumed
            .resume("thr-persisted", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    let (theirs, their_fake) = codex_over(
        &client,
        turn(),
        CodexOptions {
            config: Some(json!({ "inheritAmbientConfig": true })),
            ..CodexOptions::default()
        },
    );
    events_of(&theirs.start(&start_opts(json!({}))).expect("a turn")).await;
    json!({ "started": off(&started_fake.launch(0)), "resumed": off(&resumed_fake.launch(0)), "onTheirOwnSetup": off(&their_fake.launch(0)) })
}

async fn codex_resumed_usage() -> Value {
    // The app-server restates the thread's total when it is resumed, and the client reports a
    // turn's share of it; the core's tally adds those up.
    let first = codex_turn(
        vec![
            note::turn_started(),
            note::agent_message("done"),
            note::token_usage(1_000_000, 100_000),
            note::turn_completed(),
        ],
        json!({}),
        CodexOptions::default(),
    )
    .await;
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "after": {
            "thread/resume": [note::token_usage_on((1_000_000, 0, 100_000), "turn-0", "thr-fake", (1_000_000, 0, 100_000))],
            "turn/start": [note::turn_started(), note::agent_message("done again"), note::token_usage(1_300_000, 120_000), note::turn_completed()],
        } }),
        CodexOptions::default(),
    );
    let second = events_of(
        &provider
            .resume("thr-fake", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    recorded_on_thread(&first, &second)
}

async fn codex_fork_usage() -> Value {
    // `thread/fork` copies the thread's total into the copy; what its own response used (`last`)
    // says where the copy began.
    let first = codex_turn(
        vec![
            note::turn_started(),
            note::agent_message("done"),
            note::token_usage(1_000_000, 100_000),
            note::turn_completed(),
        ],
        json!({}),
        CodexOptions::default(),
    )
    .await;
    let client = client();
    let (provider, _) = codex_over(
        &client,
        json!({ "forkId": "thr-fork", "after": { "turn/start": [
            note::turn_started_on("turn-1", "thr-fork"),
            note::agent_message_on("reviewed", "m", "turn-1", "thr-fork"),
            note::token_usage_on((1_300_000, 0, 120_000), "turn-1", "thr-fork", (300_000, 0, 20_000)),
            note::turn_completed_on("completed", None, "turn-1", "thr-fork"),
        ] } }),
        CodexOptions::default(),
    );
    let (_, forked) = fork_read(provider.fork("thr-fake", "review the run", &in_wt()).await).await;
    recorded_on_thread(&first, &forked)
}

async fn codex_absent_hooks() -> Value {
    // A locked-down turn runs in the agent's own home, and nothing on its command line trusts a
    // folder or records a hook as reviewed — the two things a committed hook needs (EO-929).
    let home = "/tmp/codex-homes/agent-929";
    let seen = |launch: &Value| {
        let args: Vec<&str> = launch["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let overrides: Vec<&str> = args
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .map(|pair| pair[1])
            .collect();
        json!({
            "inItsOwnHome": launch["env"]["CODEX_HOME"] == home,
            "foldersTrusted": overrides.iter().filter(|o| o.starts_with("projects") || o.contains("trust_level")).count(),
            "hooksReviewed": overrides.iter().filter(|o| o.contains("trusted_hash")).count(),
        })
    };
    let turn = || json!({ "after": { "turn/start": [note::turn_started(), note::agent_message("ok"), note::turn_completed()] } });
    let options = || CodexOptions {
        codex_home: Some(Rc::new(move |_: Option<&str>| Ok(Some(home.to_owned())))),
        ..CodexOptions::default()
    };
    let client = client();
    let (started, started_fake) = codex_over(&client, turn(), options());
    events_of(&started.start(&start_opts(json!({}))).expect("a turn")).await;
    let (resumed, resumed_fake) = codex_over(&client, turn(), options());
    events_of(
        &resumed
            .resume("thr-persisted", "carry on", &in_wt())
            .expect("a turn"),
    )
    .await;
    json!({ "started": seen(&started_fake.launch(0)), "resumed": seen(&resumed_fake.launch(0)) })
}
