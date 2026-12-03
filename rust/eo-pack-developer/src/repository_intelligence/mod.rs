//! The repository index in Rust (rust/W8.md P3a): `packs/developer/repositoryIntelligence/`'s
//! switch (`gate.ts`), its rows and their transitions (`service.ts`, `transitions.ts`,
//! `repositoryIndexesRepo.ts`), the binary's catalogue and cache (`binary/`), the runtime
//! (`composition.ts`), the index step (`builtins.ts`' `index_repository`), the decisions a
//! dispatch and a handover make about an index (`agentServer.ts`, `handover.ts`), the indexer's
//! half of a person's press (`repositoryIndex.prepare/finish`), and the
//! `repositoryIntelligence:getConfig/setConfig` channels. `indexPaths.ts` was P1a's
//! (`workspace/worktrees.rs`), which the checkouts' cleanliness checks needed first.
//!
//! **Where the line is.** Everything here answers without starting the indexer: the switch, the
//! rows, and every path on which no binary is cached — the feature off, a provider this build
//! does not have, an item with no repository, a machine upstream publishes no build for. Where a
//! binary is cached, or one would be downloaded, the call goes to Node's pack whole, as the
//! trait's default asked it: running CodeWiki, delivering its query server and fetching it are
//! `codewiki/`, `agentServer.ts` and `binary/install.ts`, still TypeScript (P3b). No call is
//! answered half here and half there: each entry point decides first, before it writes anything.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/repository_index.rs`, which replays
//! `ported-repository-index.json` (`apps/desktop/src/main/shell/ported.repositoryIndex.test.ts`).

pub mod binary;
pub mod channels;
pub mod delivery;
pub mod doors;
pub mod gate;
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

/// `builtins.run` for the index step (`createIndexRepository`), where it answers without touching
/// anything: the feature off, or an item with no repository, each skipped. `None` for the rest,
/// which prepares the checkout and fetches or runs the binary (Node's, whole).
pub fn index_step(store: &Store, root: &Path, item: &Value) -> Outcome<Option<Value>> {
    let skipped = |detail: &str| {
        Ok(Some(json!({
            "outcome": { "ok": true, "result": "skipped", "detail": detail },
            "lines": [],
            "cwd": null,
            "ensured": false,
        })))
    };
    if service::runtime(store, root)?.is_none() {
        return skipped("Repository intelligence is off, so nothing was indexed.");
    }
    if item["workspaceId"].is_null() {
        return skipped("This ticket has no repository, so there was nothing to index.");
    }
    Ok(None)
}

// ── How the core reaches it (`Pack`'s methods) ──────────────────────────────────────────────

use eo_core::core::supervisor::seams::{LocalFuture, Pack as Link};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_core::pack::Answered;

fn answered(answer: Result<Value, String>) -> Answered {
    Box::pin(std::future::ready(answer))
}

/// `Pack::repository_index` (`repositoryIndex.prepare/finish`): answered here where the press
/// needs no binary, handed to Node's pack whole where it does (see [`doors`]). Node's pack as
/// before where no supervisor is installed on this thread.
pub fn repository_index(node: &dyn Link, method: &str, args: Value) -> Answered {
    let Some(store) = eo_core::pack::supervisor_store() else {
        return node.call("repositoryIndex", method, args, None);
    };
    let id = crate::answering::js_string(&args["id"]);
    match method {
        "prepare" => match doors::prepare(&store, &root_for(&store), None, &id) {
            Ok(doors::Prepared::Answer(answer)) => answered(Ok(answer)),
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
            Some(answer) => answered(answer),
            None => node.call("repositoryIndex", "finish", args, None),
        },
        _ => node.call("repositoryIndex", method, args, None),
    }
}

/// `Pack::run_builtin` for `index_repository`: skipped here where nothing is to be touched, the
/// rest Node's whole.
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
    match index_step(&store, &root_for(&store), &item) {
        Ok(Some(answer)) => answered(Ok(answer)),
        Ok(None) => node.call("builtins", "run", args, cancel),
        Err(thrown) => answered(Err(thrown.0)),
    }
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

/// The git kind's `lend` (`kinds.lend`): what this checkout lends a turn of the index, or `None`
/// where a binary is cached and Node's pack delivers it.
pub fn lend(store: &Store, item: &Value, agent: &Value, cwd: &str) -> Outcome<Option<Value>> {
    let name = crate::answering::js_string(&agent["name"]);
    delivery::lend(
        store,
        &root_for(store),
        &delivery::Turn {
            item,
            agent_name: &name,
            worktree_path: cwd,
        },
    )
}

/// The git kind's `syncIndex` (`kinds.syncIndex`): the index brought up to date at handover, or
/// `None` where a binary is cached and Node's pack syncs it.
pub fn sync_index(store: &Store, item: &Value, agent: &Value, cwd: &str) -> Outcome<Option<Value>> {
    let name = crate::answering::js_string(&agent["name"]);
    delivery::sync_index(
        store,
        &root_for(store),
        &delivery::Turn {
            item,
            agent_name: &name,
            worktree_path: cwd,
        },
    )
}
