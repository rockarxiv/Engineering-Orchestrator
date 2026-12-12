//! The git kind's checkouts in Rust (rust/W8.md P1a): `packs/developer/workspace/`'s
//! `gitKind.ts` (`prepare`, `attach`, `release`, `releaseStale`, `referenceCheckout`,
//! `capacityKeyOf`), `worktrees.ts`, `git.ts`, `dispatchWorkspace.ts`, `referenceCheckouts.ts`,
//! `branchPrefix.ts`, `workName.ts`, `excludes.ts`, `borrowed.ts` and `remoteRef.ts`; the
//! attachment table; the `worktrees:list` and `worktrees:release` channels; and what deleting
//! items asks of the checkouts (`items.heldWorktrees/removeWorktree/releaseReferenceCheckouts`).
//!
//! Held to the TypeScript by `apps/shell/tests/ported/git_kind.rs`, which replays
//! `apps/shell/tests/fixtures/ported-git-kind.json` (recorded by
//! `apps/desktop/src/main/shell/ported.gitKind.test.ts`) against real git in scratch
//! repositories.
//!
//! P1b's verifying and stacking: `verify.ts`, `implementationVerifier.ts` and the kind's
//! verifiers and artifacts (`verifiers`), `stackTarget.ts`, `stackDecision.ts`, `stackAnswer.ts`,
//! `restack.ts` and the merge state they ask (`merge_state`), `stackGateWarning.ts` and
//! `sandboxWritable.ts`. Held by `apps/shell/tests/ported/git_verify.rs`, which replays
//! `ported-git-verify.json` (`ported.gitVerify.test.ts`) against scratch repositories and a
//! scratch remote.
//!
//! LF-3's `create_worktree` builtin step (`create_worktree_step`), the shipped Delivery pipeline's
//! first, is the kind's own `prepare` run as `builtins.ts`' `createWorktree` runs it; held by the
//! end of `ported-git-kind.json`'s story.
//!
//! What a checkout asks of the pack's other parts that are still Node's goes over the pack link as
//! a `kinds.*` call of its own ([`Forward`]): what a turn is lent besides its fence and its
//! sandbox (`kinds.lend`: the repository index's server, P3a), and the index's sync at handover
//! (`kinds.syncIndex`, P3a).

pub mod borrowed;
pub mod branch_prefix;
pub mod channels;
pub mod create_worktree_step;
pub mod dispatch_workspace;
pub mod excludes;
pub mod git;
pub mod git_kind;
pub mod implementation_verifier;
pub mod item_work;
pub mod merge_state;
pub mod reference_checkouts;
pub mod remote_ref;
pub mod restack;
pub mod sandbox_writable;
pub mod stack_decision;
pub mod stack_gate_warning;
pub mod stack_target;
pub mod state;
pub mod verifiers;
pub mod verify;
pub mod work_name;
pub mod worktrees;

use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_core::pack::Answered;
use serde_json::Value;

/// `GIT_WORKTREE_KIND`.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";

/// What the checkouts ask of the pack's parts still in Node: `kinds.<method>` over the pack link.
pub trait Forward {
    fn ask(&self, method: &str, args: Value, cancel: Option<AbortSignal>) -> Answered;
}

/// The core's link to Node's pack, asked `kinds.<method>`.
pub struct OverLink<'a>(pub &'a dyn eo_core::core::supervisor::seams::Pack);

impl Forward for OverLink<'_> {
    fn ask(&self, method: &str, args: Value, cancel: Option<AbortSignal>) -> Answered {
        self.0.call("kinds", method, args, cancel)
    }
}

/// The pack the supervisor asks, held for an answer that asks it again after an await.
struct OverPack(std::rc::Rc<dyn eo_core::core::supervisor::seams::Pack>);

impl Forward for OverPack {
    fn ask(&self, method: &str, args: Value, cancel: Option<AbortSignal>) -> Answered {
        self.0.call("kinds", method, args, cancel)
    }
}

/// The `kinds.*` methods the git kind answers in Rust.
const NATIVE_KIND_METHODS: [&str; 8] = [
    "prepare",
    "attach",
    "verify",
    "artifacts",
    "syncIndexAtHandover",
    "release",
    "releaseStale",
    "referenceCheckout",
];

/// `Pack::kinds_call` for the developer pack: the git kind's checkouts answered here where a
/// supervisor is installed on this thread, everything else asked of Node's pack.
pub fn kinds_call(
    node: &dyn eo_core::core::supervisor::seams::Pack,
    method: &str,
    args: Value,
    cancel: Option<AbortSignal>,
) -> Answered {
    let ours = NATIVE_KIND_METHODS.contains(&method)
        // The sweep and a reference checkout are asked of whichever kind can, and the sync at
        // handover names no kind: the attachment it carries is the table's, which this kind holds.
        && (matches!(
            method,
            "releaseStale" | "referenceCheckout" | "syncIndexAtHandover"
        ) || git_kind::is_git_kind(&args["slug"]));
    let installed = (
        eo_core::pack::supervisor_store(),
        eo_core::pack::supervisor_pack(),
    );
    let (true, (Some(store), Some(pack))) = (ours, installed) else {
        return node.call("kinds", method, args, cancel);
    };
    let mut args = args;
    if matches!(method, "verify" | "artifacts") {
        // `packMeaningInForce(db, item, role, action)`: where the core cannot vouch for it (a
        // role's own definition), the whole call is Node's, as the registry's answers are.
        let meaning = store.read(|connection| {
            Ok(
                eo_core::core::supervisor::registry_answers::pack_meaning_in_force(
                    connection,
                    args["itemId"].as_str().unwrap_or_default(),
                    args["role"].as_str(),
                    &eo_js::Js::of(&args["action"]).to_js_string(),
                ),
            )
        });
        match meaning {
            Ok(Ok(Some(meaning))) => args["packAction"] = Value::Bool(meaning),
            _ => return node.call("kinds", method, args, cancel),
        }
    }
    let method = method.to_owned();
    Box::pin(async move {
        let forward = OverPack(pack);
        let kind = git_kind::GitKind {
            store: &store,
            node: &forward,
            worktree_root: None,
        };
        kind.call(&method, &args, cancel)
            .await
            .unwrap_or_else(|| Err(format!("the git kind in Rust has no kinds.{method}")))
    })
}

/// `Pack::item_work` for the developer pack: the checkouts' part answered here, the Jira issue's
/// deletion (P4) asked of Node's pack.
pub fn item_work(
    node: &dyn eo_core::core::supervisor::seams::Pack,
    method: &str,
    args: Value,
) -> Answered {
    let ours = matches!(
        method,
        "heldWorktrees" | "removeWorktree" | "releaseReferenceCheckouts"
    );
    let (true, Some(store)) = (ours, eo_core::pack::supervisor_store()) else {
        return node.call("items", method, args, None);
    };
    let method = method.to_owned();
    Box::pin(async move {
        item_work::call(&store, &method, &args, None)
            .await
            .unwrap_or_else(|| Err(format!("the git kind in Rust has no items.{method}")))
    })
}

/// `Pack::answer_channel` for the developer pack: `worktrees:list` and `worktrees:release`.
pub fn answer_channel(
    store: &std::rc::Rc<eo_core::core::store::Store>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<eo_core::core::supervisor::seams::LocalFuture<Value>> {
    if !channels::CHANNELS.contains(&channel) {
        return None;
    }
    let store = std::rc::Rc::clone(store);
    let channel = channel.to_owned();
    let payload = payload.cloned();
    Some(Box::pin(async move {
        channels::answer(&store, &channel, payload.as_ref(), None)
            .await
            .unwrap_or(Value::Null)
    }))
}
