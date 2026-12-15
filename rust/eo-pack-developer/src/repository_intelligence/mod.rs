//! The repository index in Rust (rust/W8.md P3a, P3b): `packs/developer/repositoryIntelligence/`'s
//! switch (`gate.ts`), its rows and their transitions (`service.ts`, `transitions.ts`,
//! `repositoryIndexesRepo.ts`), the binary's catalogue and cache (`binary/`), the runtime
//! (`composition.ts`), the indexer itself (`codewiki/`), the index step (`builtins.ts`'
//! `index_repository`), what a dispatch lends an agent of an index and the sync where its work
//! changes hands (`agentServer.ts`, `handover.ts`), the broad-search nudge (`broadSearch.ts`),
//! the indexer's half of a person's press (`repositoryIndex.prepare/finish`), and the
//! `repositoryIntelligence:getConfig/setConfig` channels. `indexPaths.ts` was P1a's
//! (`workspace/worktrees.rs`), which the checkouts' cleanliness checks needed first.
//! `measurement.ts` is the gated port's whole (`measureRun`, `measureItem`, `compare`, …:
//! `desktop-packs-developer-repositoryintelligence-rs`), and nothing in the app calls it: it is
//! the scripts' (`scripts/index-adoption.mjs`), so there is nothing of it to answer here.
//!
//! **Where the line is.** All of it is here: a dispatch's `lend`, the handover's sync and the
//! nudge, the index step and a person's press (see [`doors`]), and, since rust/W8.md LF-1,
//! fetching the binary where EO's cache holds none ([`install`]: the checksum, the download, the
//! unpacking), so an empty cache is no longer a reason to ask Node's pack. Node's pack is asked
//! only where no supervisor is installed on the thread (a replay).
//!
//! Held to the TypeScript by `apps/shell/tests/ported/repository_index.rs`, which replays
//! `ported-repository-index.json` (`apps/desktop/src/main/shell/ported.repositoryIndex.test.ts`),
//! and by `apps/shell/tests/ported/index_for_agents.rs`, which replays
//! `ported-index-for-agents.json` (`ported.indexForAgents.test.ts`) against a stand-in indexer.

pub mod binary;
pub mod channels;
pub mod codewiki;
pub mod delivery;
pub mod doors;
pub mod gate;
pub mod install;
pub mod nudge;
pub mod rows;
pub mod service;

use std::path::{Path, PathBuf};

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

/// The cache the binary is fetched into: `<userData>/repositoryIntelligence`, beside the database
/// the store opened (`repositoryIntelligenceRoot(userDataPath)`), or the scratch fallback where
/// the database is in memory (`fallbackRepositoryIntelligenceRoot()`).
pub fn root_for(store: &Store) -> PathBuf {
    let database = store
        .read(|connection| Ok(connection.path().map(str::to_owned)))
        .ok()
        .flatten()
        .filter(|path| !path.is_empty());
    match database.as_deref().map(Path::new) {
        Some(path) => match path.parent() {
            Some(user_data) => binary::root_under(user_data),
            None => binary::fallback_root(),
        },
        None => binary::fallback_root(),
    }
}

/// `pack.intelligenceFingerprint`: the switch the provider cache is keyed on.
pub fn fingerprint(store: &Store) -> Outcome<Value> {
    Ok(json!(gate::fingerprint(&gate::read_on(store)?)))
}

/// `INDEX_REPOSITORY_ACTION`.
pub const INDEX_REPOSITORY_ACTION: &str = "index_repository";

/// `UNREADABLE_REASON` (`builtins.ts`): what the step says where the tool's own account of a
/// failed build was not a sentence EO could repeat.
const UNREADABLE_BUILD: &str = "The repository index could not be built, and the tool's account of why was not a sentence EO could repeat.";

/// What `builtins.run` answers: `{ outcome, lines, cwd, ensured }`.
fn step_answer(outcome: Value, lines: Vec<String>, cwd: Option<&str>) -> Value {
    json!({ "outcome": outcome, "lines": lines, "cwd": cwd, "ensured": false })
}

/// What the index step is asked with, beside the store.
pub struct IndexStep<'a> {
    /// The cache the binary is fetched into.
    pub root: &'a Path,
    /// Where item worktrees are cut; `~/.eo/worktrees` when none is given.
    pub worktree_root: Option<&'a str>,
    /// Aborted when the run has been stopped (EO-149).
    pub signal: Option<AbortSignal>,
    /// The clock a build's duration is read off.
    pub now: &'a dyn Fn() -> i64,
}

/// `builtins.run` for the index step (`createIndexRepository`, EO-149): the checkout prepared
/// and described, so the agents that follow can query it rather than rediscover it. Nothing here
/// blocks the item: every way it can go wrong is `{ ok: false }` with a sentence.
///
/// The binary is fetched first where EO's cache holds none (`ensureInstalled()`), narrated in the
/// step's lines; where it cannot be, the reason is written onto the index's row and the step
/// fails with it. Always `Some` since rust/W8.md LF-1: nothing is left for Node's pack.
pub async fn index_step(
    store: &Store,
    step: &IndexStep<'_>,
    args: &Value,
    item: &Value,
) -> Outcome<Option<Value>> {
    let skipped = |detail: &str| {
        Ok(Some(step_answer(
            json!({ "ok": true, "result": "skipped", "detail": detail }),
            Vec::new(),
            None,
        )))
    };
    // The gate first, before anything else is touched.
    if service::runtime(store, step.root)?.is_none() {
        return skipped("Repository intelligence is off, so nothing was indexed.");
    }
    let Some(workspace_id) = item["workspaceId"].as_str() else {
        return skipped("This ticket has no repository, so there was nothing to index.");
    };

    let lines = std::cell::RefCell::new(Vec::<String>::new());
    let report = |text: &str| lines.borrow_mut().push(text.to_owned());
    let failed = |reason: &str, options: Option<&Value>, cwd: Option<&str>| {
        let mut outcome = json!({ "ok": false, "reason": reason });
        if let Some(options) = options.filter(|options| !options.is_null()) {
            outcome["options"] = options.clone();
        }
        Ok(Some(step_answer(outcome, lines.borrow().clone(), cwd)))
    };

    // The same idempotent preparation `create_worktree` does, so this step still works in a
    // pipeline somebody has removed that one from. Only a checkout of this pack's own kind.
    let kind = crate::workspace::state::with_deps(store, |deps| {
        eo_core::core::supervisor::workspace_resolution::resolve_item_workspace(deps, item)
    })?["kind"]
        .clone();
    if !crate::workspace::git_kind::is_git_kind(&kind) {
        return failed(
            &format!(
                "\"{INDEX_REPOSITORY_ACTION}\" cannot prepare a \"{}\" workspace: that kind is the core's, and a pack's function works in its own pack's.",
                crate::answering::js_string(&kind)
            ),
            None,
            None,
        );
    }
    let prepared = match crate::workspace::dispatch_workspace::prepare_reporting(
        store,
        step.worktree_root,
        item,
        INDEX_REPOSITORY_ACTION,
        step.signal.as_ref(),
        Some(&report),
    )
    .await
    {
        Ok(prepared) => prepared,
        // What the runner threw is the step's refusal (`builtins.run`'s `catch`).
        Err(thrown) => return failed(&thrown, None, None),
    };
    if prepared["ok"] != true {
        return failed(
            prepared["reason"].as_str().unwrap_or_default(),
            prepared.get("options"),
            None,
        );
    }
    let cwd = prepared["workspace"]["cwd"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // The run's row says where it worked, unless the row is still the step's to make.
    if args["ensure"].is_null() {
        eo_core::core::store::runs::update_run(
            store,
            &crate::answering::js_string(&args["runId"]),
            &json!({ "cwd": cwd }),
        )?;
    }
    let target = service::Target {
        workspace_id: workspace_id.to_owned(),
        item_id: item["id"].as_str().map(str::to_owned),
        workspace_path: cwd.clone(),
    };

    // `ensureInstalled()`: the cached binary (what an earlier pin left behind reclaimed), or one
    // fetched now. Where there is none, the reason is recorded before routing on: no build was
    // attempted, so nothing else would leave a row.
    let executable = match install::ensure_installed(step.root, step.signal.as_ref(), &report).await
    {
        Ok(executable) => executable,
        Err(reason) => {
            let _ = service::Service {
                store,
                unavailable: &reason,
            }
            .record_unavailable(&target, &reason)?;
            return failed(
                &service::sayable(&reason, UNREADABLE_BUILD),
                None,
                Some(&cwd),
            );
        }
    };

    report(&format!("Indexing {cwd}."));
    let indexer = service::Indexer {
        store,
        provider: codewiki::Provider {
            executable,
            signal: step.signal.clone(),
            now: step.now,
        },
    };
    let index = match indexer.ensure_indexed(&target).await {
        Ok(Ok(index)) => index,
        // The service has already written `failed` and the reason onto the row.
        Ok(Err(reason)) => {
            return failed(
                &service::sayable(&reason, UNREADABLE_BUILD),
                None,
                Some(&cwd),
            );
        }
        Err(thrown) => return failed(&thrown.0, None, Some(&cwd)),
    };
    // The row's own fields rather than anything the tool printed.
    let at = index["indexedCommitSha"]
        .as_str()
        .map(|sha| format!(" at {}", sha.chars().take(12).collect::<String>()))
        .unwrap_or_default();
    let detail = format!("Indexed {cwd}{at}.");
    Ok(Some(step_answer(
        json!({ "ok": true, "result": "indexed", "detail": detail }),
        lines.into_inner(),
        Some(&cwd),
    )))
}

// ── How the core reaches it (`Pack`'s methods) ──────────────────────────────────────────────

use eo_core::core::supervisor::seams::{LocalFuture, Pack as Link};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_core::pack::Answered;

fn answered(answer: Result<Value, String>) -> Answered {
    Box::pin(std::future::ready(answer))
}

/// `Pack::repository_index` (`repositoryIndex.prepare/finish`): answered here, the binary
/// fetched first where EO's cache holds none (see [`doors`]). Node's pack as before where no
/// supervisor is installed on this thread.
pub fn repository_index(node: &dyn Link, method: &str, args: Value) -> Answered {
    let Some(store) = eo_core::pack::supervisor_store() else {
        return node.call("repositoryIndex", method, args, None);
    };
    let id = crate::answering::js_string(&args["id"]);
    match method {
        "prepare" => match doors::prepare(&store, &root_for(&store), None, &id) {
            Ok(doors::Prepared::Answer(answer)) => answered(Ok(answer)),
            Ok(doors::Prepared::Fetch(fetching)) => Box::pin(async move {
                let root = root_for(&store);
                doors::fetch_and_hold(&store, &root, &id, fetching).await
            }),
            Ok(doors::Prepared::Node) => {
                let asked = node.call("repositoryIndex", "prepare", args, None);
                Box::pin(async move {
                    let answer = asked.await;
                    doors::node_prepared(&id, &answer);
                    answer
                })
            }
            Err(thrown) => answered(Err(thrown.0)),
        },
        "finish" => match doors::finish(&id, args["refused"].as_str()) {
            doors::Finished::Answer(answer) => answered(answer),
            doors::Finished::Node => node.call("repositoryIndex", "finish", args, None),
            doors::Finished::Held(held) => Box::pin(async move {
                let verb = crate::answering::js_string(&args["verb"]);
                doors::work(&store, None, held, &id, &verb).await
            }),
        },
        _ => node.call("repositoryIndex", method, args, None),
    }
}

/// `Pack::run_builtin` for `index_repository`: the step run here, the binary fetched first where
/// EO's cache holds none.
pub fn run_index_step(node: &dyn Link, args: Value, cancel: Option<AbortSignal>) -> Answered {
    let Some(store) = eo_core::pack::supervisor_store() else {
        return node.call("builtins", "run", args, cancel);
    };
    let item = match crate::answering::read(&store, |connection| {
        crate::answering::require_item(connection, &args["itemId"])
    }) {
        Ok(item) => item,
        Err(error) => return answered(Err(error)),
    };
    // Node's pack, asked only if the step turns out to be its: after the step has decided, and
    // before it has touched anything.
    let Some(pack) = eo_core::pack::supervisor_pack() else {
        return node.call("builtins", "run", args, cancel);
    };
    Box::pin(async move {
        let root = root_for(&store);
        let now = || store.now();
        let step = IndexStep {
            root: &root,
            worktree_root: None,
            signal: cancel.clone(),
            now: &now,
        };
        match index_step(&store, &step, &args, &item).await {
            Ok(Some(answer)) => Ok(answer),
            Ok(None) => pack.call("builtins", "run", args, cancel).await,
            Err(thrown) => Err(thrown.0),
        }
    })
}

/// `Pack::answer_channel` for `repositoryIntelligence:getConfig/setConfig`.
pub fn answer_channel(
    store: &std::rc::Rc<Store>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let answer = channels::answer(store, channel, payload, None)?;
    Some(Box::pin(std::future::ready(answer)))
}

/// How a lent server is wrapped on this thread's supervisor: `eo-mcp-supervisor` where this
/// launch chose it (the core's own Node context's `supervisor.binary`, rust/W8.md N1), else the
/// Node it launches module hosts with (`node.execPath`, which is what its adapters compare a
/// launch against) and the supervisor's script beside the `eo` server's. Read from the core's
/// composition rather than asked as `engine.providerFacts` on every dispatch, which would also
/// ask for the pack's fingerprint (rust/W8.md LE-2). None where no supervisor is installed or the
/// script is not known, and the provider's command line is handed over untouched, as the
/// TypeScript does with no `superviseWith`.
fn supervise_here() -> Option<delivery::Supervise> {
    let script = eo_core::pack::mcp_server_supervisor_script()?;
    let facts = json!({ "node": eo_core::pack::supervisor_node_context()? });
    let exec_path = facts["node"]["execPath"].as_str()?.to_owned();
    let binary = facts["node"]["supervisor"]["binary"]
        .as_str()
        .filter(|binary| !binary.is_empty())
        .map(str::to_owned);
    Some(delivery::Supervise {
        exec_path,
        script,
        binary,
    })
}

/// The git kind's `lend` (`kinds.lend`): what this checkout lends a turn of the index, `{
/// mcpServers, notices }`.
pub async fn lend(store: &Store, item: &Value, agent: &Value, cwd: &str) -> Outcome<Value> {
    let name = crate::answering::js_string(&agent["name"]);
    let supervise = supervise_here();
    let root = root_for(store);
    let now = || store.now();
    delivery::Delivery {
        store,
        root: &root,
        supervise: supervise.as_ref(),
        signal: None,
        now: &now,
    }
    .lend(&delivery::Turn {
        item,
        agent_name: &name,
        worktree_path: cwd,
    })
    .await
}

/// The git kind's `syncIndex` (`kinds.syncIndex`): the index brought up to date at handover,
/// `{ notice }`.
pub async fn sync_index(
    store: &Store,
    item: &Value,
    agent: &Value,
    cwd: &str,
    signal: Option<AbortSignal>,
) -> Outcome<Value> {
    let name = crate::answering::js_string(&agent["name"]);
    let root = root_for(store);
    let now = || store.now();
    delivery::Delivery {
        store,
        root: &root,
        supervise: None,
        signal,
        now: &now,
    }
    .sync_index(&delivery::Turn {
        item,
        agent_name: &name,
        worktree_path: cwd,
    })
    .await
}

/// `Pack::search_nudge` (`search.nudge`): the nudge for a server this pack lent. Node's pack as
/// before where no supervisor is installed on this thread.
pub fn search_nudge(node: &dyn Link, args: Value) -> Answered {
    if eo_core::pack::supervisor_store().is_none() {
        return node.call("search", "nudge", args, None);
    }
    Box::pin(async move { nudge::search_nudge(nudge::bound(&args["server"]), &args).await })
}
