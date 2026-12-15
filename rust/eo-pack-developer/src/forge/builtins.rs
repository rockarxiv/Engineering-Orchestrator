//! The forge's two builtins as `builtins.ts` runs them (`createOpenPullRequest`,
//! `createReplyOnPullRequest`), answered for `builtins.run` as `coreModuleSteps.ts` answers it:
//! the outcome, the transcript's lines, no directory prepared, and no row made.

use std::cell::RefCell;
use std::rc::Rc;

use eo_core::core::store::Store;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::open_for_item::{OpenForItem, open_pull_request_for_item};
use super::reply::{
    PostRepliesInput, PostRepliesOutcome, REPLY_ON_PULL_REQUEST_ACTION, ReplyProgress,
    parse_pull_request_url, post_replies, replies_owed, unsettled_replies,
};
use crate::workspace::state::{get_git_workspace, git_state_of, git_text};

/// `OPEN_PULL_REQUEST_ACTION`.
pub const OPEN_PULL_REQUEST_ACTION: &str = "open_pull_request";

/// `WATCH_PULL_REQUEST_ACTION`.
pub const WATCH_PULL_REQUEST_ACTION: &str = "watch_pull_request";

/// Whether this pack answers `builtins.run` for the action itself: the watch (rust/W8.md P2b),
/// which makes a check's row itself when it names it first (`ensure`), and the two other forge
/// builtins, which no check runs, when the core has no row for the run to make first.
pub fn answers(args: &Value) -> bool {
    let action = args["action"].as_str();
    action == Some(WATCH_PULL_REQUEST_ACTION)
        || (matches!(
            action,
            Some(OPEN_PULL_REQUEST_ACTION | REPLY_ON_PULL_REQUEST_ACTION)
        ) && args.get("ensure").is_none_or(Value::is_null))
}

/// `builtins.run` for one of the forge builtins: `{ outcome, lines, cwd, ensured }`, or what
/// `requireItem` throws.
pub async fn run(
    store: &Rc<Store>,
    args: &Value,
    signal: Option<&AbortSignal>,
    worktree_root: Option<&str>,
) -> Result<Value, String> {
    let item_id = crate::answering::js_string(&args["itemId"]);
    let item = crate::workspace::state::get_item(store, &item_id)
        .map_err(|thrown| thrown.0)?
        .ok_or_else(|| format!("item {item_id} not found"))?;
    let run_id = crate::answering::js_string(&args["runId"]);
    if args["action"].as_str() == Some(WATCH_PULL_REQUEST_ACTION) {
        return Ok(super::watch_builtin::run(store, &item, &run_id, args, signal).await);
    }
    let lines: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let report = |text: &str| lines.borrow_mut().push(text.to_owned());
    let outcome = match args["action"].as_str() {
        Some(OPEN_PULL_REQUEST_ACTION) => {
            let options = OpenForItem {
                store,
                worktree_root,
                report: &report,
                signal,
            };
            open_pull_request_for_item(&options, &item)
                .await
                .map(|attempt| attempt.outcome())
        }
        _ => reply_on_pull_request(store, &item, &run_id, &report, signal).await,
    };
    let outcome = outcome.unwrap_or_else(|reason| json!({ "ok": false, "reason": reason }));
    Ok(json!({ "outcome": outcome, "lines": lines.into_inner(), "cwd": null, "ensured": false }))
}

/// `ownCommentIds(db, item)`: every comment a run recorded posting.
pub(super) fn own_comment_ids(runs: &[Value]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for run in runs {
        let Some(Value::Array(posted)) = run["result"]["raw"]
            .as_object()
            .and_then(|raw| raw.get("postedCommentIds"))
        else {
            continue;
        };
        for id in posted.iter().filter_map(Value::as_str) {
            if !ids.iter().any(|held| held == id) {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 { one } else { many }.to_owned()
}

/// `createReplyOnPullRequest(run)`'s runner.
async fn reply_on_pull_request(
    store: &Store,
    item: &Value,
    run_id: &str,
    report: &dyn Fn(&str),
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    let item_id = item["id"].as_str().unwrap_or_default();
    let runs = eo_core::core::store::runs::list_runs_for_item(store, item_id)
        .map_err(|thrown| thrown.0)?;
    let owed = replies_owed(store, item_id, &runs).map_err(|thrown| thrown.0)?;
    let unsettled = unsettled_replies(&runs);
    if owed.is_empty() && unsettled.is_empty() {
        return Ok(json!({
            "ok": true,
            "result": "nothing_to_reply",
            "detail": "No pull request comment was handled since EO last replied, so there was nothing to reply to.",
        }));
    }

    let progress: RefCell<ReplyProgress> = RefCell::new(ReplyProgress::default());
    let fail = |reason: String| -> Result<Value, String> {
        let progress = progress.borrow().clone();
        let posted = progress.posted_comment_ids.len();
        let stands = if posted == 0 {
            String::new()
        } else {
            format!(
                " The {posted} repl{} posted before it stand{} and will not be posted again.",
                plural(posted, "y", "ies"),
                plural(posted, "s", "")
            )
        };
        eo_core::core::store::comments::post_comment(
            store,
            &json!({
                "itemId": item_id,
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!("\"{REPLY_ON_PULL_REQUEST_ACTION}\" could not reply on the pull request. {reason}{stands}"),
                "parseBodyMentions": false,
            }),
        )
        .map_err(|thrown| thrown.0)?;
        Ok(with_progress(
            json!({ "ok": true, "result": "failed", "detail": reason }),
            &progress,
        ))
    };
    let key = item["key"].as_str().unwrap_or_default();
    let Some(pull_request) =
        git_text(&git_state_of(item), "pullRequest").filter(|url| !url.is_empty())
    else {
        return fail(format!(
            "{key} has no pull request recorded, so there is nowhere to reply to the {} comment{} EO handled.",
            owed.len(),
            plural(owed.len(), "", "s")
        ));
    };
    let workspace = match item["workspaceId"].as_str() {
        Some(id) => get_git_workspace(store, id).map_err(|thrown| thrown.0)?,
        None => None,
    };
    let forge_kind = workspace
        .as_ref()
        .and_then(|workspace| workspace["config"]["forgeKind"].as_str());
    let Some(address) = parse_pull_request_url(&pull_request, forge_kind) else {
        return fail(format!(
            "EO cannot tell which pull request {pull_request} is: it is not a GitHub pull request or a GitLab merge request address."
        ));
    };

    let repo_path = workspace
        .as_ref()
        .and_then(|workspace| workspace["config"]["repoPath"].as_str());
    let cwd = match repo_path {
        Some(path) if std::path::Path::new(path).exists() => path.to_owned(),
        _ => tmpdir(),
    };
    let record = |now: &ReplyProgress| -> Result<(), String> {
        *progress.borrow_mut() = now.clone();
        eo_core::core::store::runs::update_run(
            store,
            run_id,
            &json!({ "result": { "raw": now.to_value(), "parsed": null } }),
        )
        .map(drop)
        .map_err(|thrown| thrown.0)
    };
    let own = own_comment_ids(&runs);
    let posted = post_replies(&PostRepliesInput {
        address: &address,
        url: &pull_request,
        owed: &owed,
        unsettled: &unsettled,
        own_comments: &own,
        cwd: &cwd,
        signal,
        report,
        record: &record,
    })
    .await;
    let outcome = match posted {
        Ok(outcome) => outcome,
        Err(error) => return fail(error),
    };
    let (progress_now, found) = match outcome {
        PostRepliesOutcome::Refused {
            refused,
            progress: now,
        } => {
            *progress.borrow_mut() = now;
            return fail(refused);
        }
        PostRepliesOutcome::Posted {
            progress: now,
            found,
        } => (now, found),
    };
    let posted = progress_now.posted_comment_ids.len() - found;
    let mut said = Vec::new();
    if posted > 0 {
        said.push(format!(
            "Replied to {posted} comment{} on {pull_request}.",
            plural(posted, "", "s")
        ));
    }
    if found > 0 {
        said.push(format!(
            "Found {found} repl{} on {pull_request} that EO posted before without recording, and recorded {} rather than post again.",
            plural(found, "y", "ies"),
            plural(found, "it", "them")
        ));
    }
    if progress_now.posted_comment_ids.is_empty() {
        return Ok(with_progress(
            json!({ "ok": true, "result": "nothing_to_reply", "detail": "Every reply owed is already on the pull request." }),
            &progress_now,
        ));
    }
    Ok(with_progress(
        json!({ "ok": true, "result": "replied", "detail": said.join(" ") }),
        &progress_now,
    ))
}

/// `{ ...outcome, ...progress }`.
fn with_progress(mut outcome: Value, progress: &ReplyProgress) -> Value {
    if let (Some(fields), Value::Object(spread)) = (outcome.as_object_mut(), progress.to_value()) {
        fields.extend(spread);
    }
    outcome
}

/// `os.tmpdir()`.
pub(super) fn tmpdir() -> String {
    let dir = std::env::temp_dir().to_string_lossy().into_owned();
    match dir.strip_suffix('/') {
        Some(stripped) if !stripped.is_empty() => stripped.to_owned(),
        _ => dir,
    }
}
