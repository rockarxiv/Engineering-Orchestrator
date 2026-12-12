//! `createWatchPullRequest` (`builtins.ts`, EO-460; rust/W8.md P2b): the watch's check, answered
//! for `builtins.run` as `coreModuleSteps.ts` answers it — the outcome, no lines, no directory,
//! and whether the check's row was made here (`ensured`), which it is the first time a note names
//! the run (`noteOnce`'s `ensureRun`).
//!
//! Each call asks the forge once (`watch::read_pull_request`) and answers `waiting` or one of its
//! results as `watch::judge_pull_request` decides, from what the item's earlier checks reported,
//! handed on and posted, read off its runs.

use std::cell::Cell;
use std::collections::HashSet;

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Map, Value, json};

use super::builtins::{WATCH_PULL_REQUEST_ACTION, own_comment_ids, tmpdir};
use super::reply::parse_pull_request_url;
use super::watch::{self, JudgeOptions};
use crate::workspace::state::{get_git_workspace, git_state_of, git_text, with_deps};

/// `WATCH_PULL_REQUEST_REPORT_READY_INPUT`.
const REPORT_READY_INPUT: &str = "reportReady";
/// `WATCH_PULL_REQUEST_READY_WHEN_INPUT`.
const READY_WHEN_INPUT: &str = "readyWhen";
/// `WATCH_PULL_REQUEST_READY_WHEN`.
const READY_WHEN: [&str; 2] = ["approved", "mergeable"];

/// What `noteOnce` is handed: where it posts, and the row it makes first.
struct Check<'a> {
    store: &'a Store,
    item: &'a Value,
    run_id: &'a str,
    /// The row a check would make (`ensure`), less nothing: `startedAt` is set after.
    ensure: Option<&'a Map<String, Value>>,
    ensured: Cell<bool>,
}

impl Check<'_> {
    fn item_id(&self) -> &str {
        self.item["id"].as_str().unwrap_or_default()
    }

    /// `ensureRun()`: the row the core would have made, made here once.
    fn ensure_run(&self) -> Outcome<()> {
        let Some(row) = self.ensure else {
            return Ok(());
        };
        if self.ensured.get() {
            return Ok(());
        }
        let mut input = row.clone();
        let started_at = input.remove("startedAt").unwrap_or(Value::Null);
        eo_core::core::store::runs::create_run(self.store, &Value::Object(input))?;
        eo_core::core::store::runs::update_run(
            self.store,
            self.run_id,
            &json!({ "startedAt": started_at }),
        )?;
        self.ensured.set(true);
        Ok(())
    }

    /// `noteOnce(context, body)`.
    fn note_once(&self, body: &str) -> Outcome<()> {
        let comments =
            eo_core::core::store::comments::list_comments_for_item(self.store, self.item_id())?;
        if comments.last().and_then(|comment| comment["body"].as_str()) == Some(body) {
            return Ok(());
        }
        self.ensure_run()?;
        eo_core::core::store::comments::post_comment(
            self.store,
            &json!({
                "itemId": self.item_id(),
                "runId": self.run_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": body,
                "parseBodyMentions": false,
            }),
        )
        .map(drop)
    }
}

/// `{ outcome, lines, cwd, ensured }` for the watch's check of `item`.
pub async fn run(
    store: &Store,
    item: &Value,
    run_id: &str,
    args: &Value,
    signal: Option<&AbortSignal>,
) -> Value {
    let check = Check {
        store,
        item,
        run_id,
        ensure: args["ensure"].as_object(),
        ensured: Cell::new(false),
    };
    let inputs = args["inputs"].as_object();
    let outcome = watch_pull_request(&check, inputs, signal)
        .await
        .unwrap_or_else(|thrown| json!({ "ok": false, "reason": thrown.0 }));
    json!({ "outcome": outcome, "lines": [], "cwd": null, "ensured": check.ensured.get() })
}

/// A refusal that is the declared `failed` result, with its note.
fn failed(check: &Check<'_>, reason: String) -> Outcome<Value> {
    check.note_once(&reason)?;
    Ok(json!({ "ok": true, "result": "failed", "detail": reason }))
}

/// `createWatchPullRequest(run)`'s runner.
async fn watch_pull_request(
    check: &Check<'_>,
    inputs: Option<&Map<String, Value>>,
    signal: Option<&AbortSignal>,
) -> Outcome<Value> {
    let item = check.item;
    let pull_request = git_text(&git_state_of(item), "pullRequest").filter(|url| !url.is_empty());
    let workspace = match item["workspaceId"].as_str() {
        Some(id) => get_git_workspace(check.store, id)?,
        None => None,
    };

    let Some(pull_request) = pull_request else {
        let key = item["key"].as_str().unwrap_or_default();
        return failed(
            check,
            format!(
                "{key} has no pull request recorded, so there is nothing for \"{WATCH_PULL_REQUEST_ACTION}\" to watch. Open one first — the step that opens pull requests records it here — or move this ticket on yourself."
            ),
        );
    };

    let Some(when) = ready_when(inputs) else {
        let said = inputs
            .and_then(|inputs| inputs.get(READY_WHEN_INPUT))
            .map(|said| serde_json::to_string(said).unwrap_or_default())
            .unwrap_or_default();
        let known = READY_WHEN
            .iter()
            .map(|known| format!("\"{known}\""))
            .collect::<Vec<_>>()
            .join(" or ");
        return failed(
            check,
            format!(
                "This step's \"{READY_WHEN_INPUT}\" input is {said}, which \"{WATCH_PULL_REQUEST_ACTION}\" does not know. Set it to {known}, or leave it unset for \"approved\"."
            ),
        );
    };

    let forge_kind = workspace
        .as_ref()
        .and_then(|workspace| workspace["config"]["forgeKind"].as_str());
    let Some(address) = parse_pull_request_url(&pull_request, forge_kind) else {
        return failed(
            check,
            format!(
                "EO cannot tell which pull request {pull_request} is: it is not a GitHub pull request or a GitLab merge request address, so \"{WATCH_PULL_REQUEST_ACTION}\" has nothing it can ask the forge about."
            ),
        );
    };

    let repo_path = workspace
        .as_ref()
        .and_then(|workspace| workspace["config"]["repoPath"].as_str());
    let cwd = match repo_path {
        Some(path) if std::path::Path::new(path).exists() => path.to_owned(),
        _ => tmpdir(),
    };
    let snapshot = match watch::read_pull_request(&address, &pull_request, &cwd, signal).await {
        Ok(snapshot) => snapshot,
        Err(unread) => {
            if unread.problem != "error" {
                check.note_once(&format!(
                    "\"{WATCH_PULL_REQUEST_ACTION}\" could not check {pull_request}. {}",
                    unread.reason
                ))?;
            }
            return Ok(json!({ "ok": false, "reason": unread.reason }));
        }
    };

    let item_id = check.item_id();
    let runs = eo_core::core::store::runs::list_runs_for_item(check.store, item_id)?;
    let step_id = item["stepId"].as_str();
    let (stay, watch_row, quiet) = with_deps(check.store, |deps| {
        let stay = check
            .store
            .read(|connection| eo_core::core::repo::watches::watch_stay_of(connection, item))?;
        let watch_row = match step_id {
            Some(step_id) => {
                eo_core::core::supervisor::watches::current_watch(deps, item, step_id)?
            }
            None => None,
        };
        let quiet = eo_core::core::supervisor::watches::has_quiet_check(deps, item_id, &stay)?;
        Ok((stay, watch_row, quiet))
    })?;
    let posted_this_stay: HashSet<String> = watch_row
        .as_ref()
        .and_then(|row| row["postedNewsIds"].as_array())
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let reported = reported_news_ids(&runs, item, &stay, watch_row.as_ref());
    let handled = handled_ids(&runs);
    let own: HashSet<String> = own_comment_ids(&runs).into_iter().collect();
    let judged = watch::judge_pull_request(
        &snapshot,
        &JudgeOptions {
            report_ready: reports_ready(inputs),
            ready_when: when,
            stay: &stay,
            checked_this_stay: quiet || checked_on_a_run(&runs, &stay),
            reported: &reported,
            reported_this_stay: &posted_this_stay,
            handled: &handled,
            own_comments: &own,
        },
    );
    let mut outcome = json!({
        "ok": true,
        "result": judged.result,
        "detail": judged.detail,
        "stay": stay,
        "handled": judged.handled,
    });
    if !judged.news.is_empty() {
        outcome["news"] = watch::news_value(&judged.news);
    }
    Ok(outcome)
}

/// A watch run's `result.raw`, where it has one.
fn watch_raw(run: &Value) -> Option<&Map<String, Value>> {
    if run["action"].as_str() != Some(WATCH_PULL_REQUEST_ACTION) || run["result"].is_null() {
        return None;
    }
    run["result"]["raw"].as_object()
}

/// `reportedNewsIds(db, item, stay)`.
fn reported_news_ids(
    runs: &[Value],
    item: &Value,
    stay: &str,
    watch_row: Option<&Value>,
) -> HashSet<String> {
    let posted = |id: &str| {
        watch_row
            .and_then(|row| row["postedNewsIds"].as_array())
            .is_some_and(|ids| ids.iter().any(|held| held.as_str() == Some(id)))
    };
    let mut ids = HashSet::new();
    for run in runs {
        let Some(Value::Array(news)) = watch_raw(run).and_then(|raw| raw.get("news")) else {
            continue;
        };
        for entry in news {
            let Some(id) = entry.get("id").and_then(Value::as_str) else {
                continue;
            };
            ids.insert(id.to_owned());
            let parked_here =
                run["status"].as_str() == Some("awaiting_input") && run["stepId"] == item["stepId"];
            if let Some(commit) = watch::legacy_ready_commit(id) {
                let counts = match watch_row {
                    None => parked_here,
                    Some(_) => posted(id),
                };
                if counts {
                    ids.insert(watch::ready_news_id(commit, stay));
                }
            }
        }
    }
    ids
}

/// `handledIds(db, item)`.
fn handled_ids(runs: &[Value]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for run in runs {
        let Some(raw) = watch_raw(run) else {
            continue;
        };
        let recorded: Vec<Option<&str>> = match (raw.get("handled"), raw.get("news")) {
            (Some(Value::Array(handled)), _) => handled.iter().map(Value::as_str).collect(),
            (_, Some(Value::Array(news))) => news
                .iter()
                .map(|entry| entry.get("id").and_then(Value::as_str))
                .collect(),
            _ => Vec::new(),
        };
        ids.extend(recorded.into_iter().flatten().map(str::to_owned));
    }
    ids
}

/// `checkedThisStay(db, item, stay)`'s second half: a judged answer on a run names its stay.
fn checked_on_a_run(runs: &[Value], stay: &str) -> bool {
    runs.iter().any(|run| {
        run["action"].as_str() == Some(WATCH_PULL_REQUEST_ACTION)
            && run["result"]["raw"]
                .as_object()
                .and_then(|raw| raw.get("stay"))
                .and_then(Value::as_str)
                == Some(stay)
    })
}

/// `reportsReady(inputs)`.
fn reports_ready(inputs: Option<&Map<String, Value>>) -> bool {
    matches!(
        inputs.and_then(|inputs| inputs.get(REPORT_READY_INPUT)),
        Some(Value::Bool(true))
    ) || inputs.and_then(|inputs| inputs.get(REPORT_READY_INPUT))
        == Some(&Value::String("true".to_owned()))
}

/// `readyWhen(inputs)`: `approved` when the step does not say, None for a word it does not know.
fn ready_when(inputs: Option<&Map<String, Value>>) -> Option<&'static str> {
    match inputs.and_then(|inputs| inputs.get(READY_WHEN_INPUT)) {
        None | Some(Value::Null) => Some("approved"),
        Some(Value::String(said)) if said.is_empty() => Some("approved"),
        Some(Value::String(said)) => READY_WHEN.iter().copied().find(|known| known == said),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_when_reads_the_input_as_the_typescript_does() {
        let inputs = |value: Value| json!({ READY_WHEN_INPUT: value });
        assert_eq!(ready_when(None), Some("approved"));
        assert_eq!(ready_when(inputs(json!("")).as_object()), Some("approved"));
        assert_eq!(
            ready_when(inputs(json!("mergeable")).as_object()),
            Some("mergeable")
        );
        assert_eq!(ready_when(inputs(json!("merged")).as_object()), None);
        assert_eq!(ready_when(inputs(json!(1)).as_object()), None);
    }

    #[test]
    fn report_ready_is_a_switch_or_the_word() {
        let inputs = |value: Value| json!({ REPORT_READY_INPUT: value });
        assert!(reports_ready(inputs(json!(true)).as_object()));
        assert!(reports_ready(inputs(json!("true")).as_object()));
        assert!(!reports_ready(inputs(json!("yes")).as_object()));
        assert!(!reports_ready(None));
    }
}
