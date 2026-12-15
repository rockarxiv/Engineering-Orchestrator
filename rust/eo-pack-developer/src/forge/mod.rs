//! rust/W8.md P2a: the forge's pull requests — the `gh`/`glab` runner every forge call goes
//! through, the text a pull request opens with, opening one for an item, and replying on one —
//! and the two builtins that run them, answered under `pack-developer`. Since P2b, watching one
//! too (`watch`, `watch_builtin`) and the branch one targets (`target_branch`).

pub mod body;
pub mod builtins;
pub mod channels;
pub mod cli;
pub mod comment_plans;
pub mod errors;
pub mod open_for_item;
pub mod open_pull_request;
pub mod reply;
pub mod review_appendix;
pub mod template;
pub mod watch;
pub mod watch_builtin;

/// `forge.targetBranch` (rust/W8.md P2b), as `shellAnswers.ts` answers `pullRequestTargetBranch`:
/// null for an item that is gone.
pub async fn target_branch(
    store: &eo_core::core::store::Store,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let id = crate::answering::js_string(&args["itemId"]);
    let Some(item) = crate::workspace::state::get_item(store, &id).map_err(|thrown| thrown.0)?
    else {
        return Ok(serde_json::Value::Null);
    };
    open_for_item::pull_request_target_branch(store, &item, None).await
}
