//! `forge/openForItem.ts`: opening one item's pull request inline, as the `open_pull_request`
//! builtin runs it (EO-77), retrying only what is worth retrying, three attempts a few seconds
//! apart within a deadline, since it holds the one dispatch slot (invariant 10). The result the
//! step reports is the one that happened; every engine note it posts says why (invariant 8).

use std::time::{Duration, Instant};

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::body::PullRequestFacts;
use super::errors::classify_forge_error;
use super::open_pull_request::{
    Local, OpenPullRequestInput, OwnPushLease, PushHooks, ReviewerRequest, open_pull_request,
};
use crate::workspace::git::{self, GitOptions, PushDestination, PushLease, PushOutcome};
use crate::workspace::merge_state::{
    MergeStateInput, forge_pull_request_state, resolve_merge_state,
};
use crate::workspace::stack_decision::{dependency_closure, stacks_on};
use crate::workspace::stack_target::{base_ref_for, resolve_stack_target_with_answer};
use crate::workspace::state::{
    enqueue_jira, get_git_workspace, get_item, git_state_of, git_text, jira_state_of, post_note,
    update_git,
};
use crate::workspace::work_name::{WorkNameKind, item_branch_name, work_name_for};
use crate::workspace::worktrees::{
    default_worktree_root, without_repository_index, worktree_path_for,
};

/// `ItemPullRequestOutcome`, with the attempt's `retryable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    Opened(String),
    Skipped(String),
    UncommittedChanges(String),
    RemoteDiverged(String),
    Failed {
        reason: String,
        options: Option<Vec<String>>,
    },
    Retryable(String),
}

impl Attempt {
    fn failed(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
            options: None,
        }
    }

    /// The builtin's outcome, as `createOpenPullRequest` reports it.
    pub fn outcome(&self) -> Value {
        let (result, detail) = match self {
            Self::Opened(detail) => ("opened", detail),
            Self::Skipped(detail) => ("skipped", detail),
            Self::UncommittedChanges(detail) => ("uncommitted_changes", detail),
            Self::RemoteDiverged(detail) => ("remote_diverged", detail),
            Self::Failed { reason, options } => {
                let mut refused = json!({ "ok": false, "reason": reason });
                if let Some(options) = options {
                    refused["options"] = json!(options);
                }
                return refused;
            }
            Self::Retryable(reason) => return json!({ "ok": false, "reason": reason }),
        };
        json!({ "ok": true, "result": result, "detail": detail })
    }
}

/// `RETRY_DELAYS_MS`.
const RETRY_DELAYS_MS: [u64; 2] = [2_000, 5_000];

/// `RETRY_DEADLINE_MS`.
const RETRY_DEADLINE_MS: u64 = 3 * 60_000;

/// `OpenForItemOptions`, as the builtin passes them.
pub struct OpenForItem<'a> {
    pub store: &'a Store,
    /// Where `~/.eo/worktrees/<KEY>` lives, when it is not there.
    pub worktree_root: Option<&'a str>,
    /// Where each step of the send says what it did, for the transcript.
    pub report: &'a dyn Fn(&str),
    /// Aborted when a person cancels the run.
    pub signal: Option<&'a AbortSignal>,
}

fn thrown(thrown: eo_core::core::store::Thrown) -> String {
    thrown.0
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// A git workspace's configuration field, as text.
fn config(workspace: &Value, key: &str) -> String {
    text(&workspace["config"], key)
}

/// `openPullRequestForItem(db, item, options)`.
pub async fn open_pull_request_for_item(
    options: &OpenForItem<'_>,
    item: &Value,
) -> Result<Attempt, String> {
    let deadline = Instant::now() + Duration::from_millis(RETRY_DEADLINE_MS);
    let expired = Attempt::failed(format!(
        "The forge did not finish answering within {}s, so EO stopped rather than hold the board any longer.",
        RETRY_DEADLINE_MS / 1000
    ));
    let attempts = async {
        let stopped = || -> Option<Attempt> {
            if options.signal.is_some_and(AbortSignal::aborted) {
                return Some(Attempt::failed(
                    "The run was cancelled before the pull request could be opened.",
                ));
            }
            (Instant::now() >= deadline).then(|| expired.clone())
        };
        let mut attempt = 0usize;
        loop {
            if let Some(halted) = stopped() {
                return Ok(halted);
            }
            let id = text(item, "id");
            let current = get_item(options.store, &id)
                .map_err(thrown)?
                .unwrap_or_else(|| item.clone());
            let outcome = attempt_once(options, &current).await?;
            let Attempt::Retryable(reason) = outcome else {
                return Ok(outcome);
            };
            if let Some(halted) = stopped() {
                return Ok(halted);
            }
            let Some(delay) = RETRY_DELAYS_MS.get(attempt).copied() else {
                return Ok(Attempt::failed(format!(
                    "{reason}\n\nEO tried {} times.",
                    RETRY_DELAYS_MS.len() + 1
                )));
            };
            if Instant::now() >= deadline {
                (options.report)(&format!(
                    "Giving up after {} attempts — this has already taken longer than one step should hold the board.",
                    attempt + 1
                ));
                return Ok(Attempt::failed(format!(
                    "{reason}\n\nEO stopped retrying after {}s.",
                    RETRY_DEADLINE_MS / 1000
                )));
            }
            (options.report)(&format!(
                "Attempt {} failed with something worth trying again, so waiting {}s: {reason}",
                attempt + 1,
                (delay as f64 / 1000.0).round()
            ));
            let cancelled = async {
                match options.signal {
                    Some(signal) => signal.aborted_future().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(delay)) => {}
                () = cancelled => {}
            }
            attempt += 1;
        }
    };
    let expired_at = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline));
    tokio::select! {
        outcome = attempts => outcome,
        () = expired_at => Ok(expired),
    }
}

/// `attemptOnce(db, item, run, options)`.
async fn attempt_once(options: &OpenForItem<'_>, item: &Value) -> Result<Attempt, String> {
    let store = options.store;
    let key = text(item, "key");
    if item["container"] == true {
        return Ok(Attempt::Skipped(format!(
            "{key} holds work rather than carrying changes of its own, so there is nothing to open a pull request for."
        )));
    }
    let Some(workspace_id) = item["workspaceId"].as_str().filter(|id| !id.is_empty()) else {
        return Ok(Attempt::Skipped(
            "This ticket has no repository.".to_owned(),
        ));
    };
    let state = git_state_of(item);
    let Some(branch) = git_text(&state, "branch").filter(|branch| !branch.is_empty()) else {
        return Ok(Attempt::Skipped(
            "This ticket has no branch, so there is nothing to open a pull request from."
                .to_owned(),
        ));
    };
    let pull_request = git_text(&state, "pullRequest").filter(|url| !url.is_empty());
    let already_open = pull_request
        .as_ref()
        .map(|url| Attempt::Opened(format!("Already open: {url}")));

    let workspace = get_git_workspace(store, workspace_id).map_err(thrown)?;
    let opens = workspace
        .as_ref()
        .is_some_and(|workspace| workspace["config"]["forgeOpenPr"] == true);
    if let Some(already_open) = &already_open
        && !opens
    {
        return Ok(already_open.clone());
    }
    let Some(workspace) = workspace else {
        return Ok(Attempt::failed(format!(
            "{key} points at a repository that no longer exists, so EO cannot open a pull request for it."
        )));
    };
    if !opens {
        return Ok(Attempt::Skipped(
            "This repository is not configured to open pull requests.".to_owned(),
        ));
    }

    // 1. Nothing uncommitted.
    let worktree_path = worktree_path_for(&key, &root_of(options));
    let paths = match uncommitted_in(&worktree_path, options.report).await {
        Ok(paths) => paths,
        Err(error) => {
            return Ok(Attempt::failed(format!(
                "EO could not read the status of this ticket's worktree at `{worktree_path}`, so it cannot tell whether anything there is uncommitted. Nothing was pushed and no pull request was opened or updated.\n\n{}\n\nRun `git status` in that directory and repair what it reports — or, if nothing in it is worth keeping, remove the directory — and this step can run again.",
                git::code_span(&error)
            )));
        }
    };
    if !paths.is_empty() {
        post_note(store, &text(item, "id"), &uncommitted_note(&branch, &paths)).map_err(thrown)?;
        return Ok(Attempt::UncommittedChanges(format!(
            "{} uncommitted {} in the worktree, so nothing was pushed.",
            paths.len(),
            if paths.len() == 1 { "path" } else { "paths" }
        )));
    }

    // 2. Push, on every pass.
    if let (Some(already_open), Some(pull_request)) = (already_open, pull_request) {
        let ended =
            recorded_pull_request_ended(options, &workspace, item, &branch, &pull_request).await?;
        return match ended {
            Recorded::StillOpen => {
                push_already_open(options, &workspace, item, &branch, &already_open, false).await
            }
            Recorded::Settled(outcome) => Ok(outcome),
            Recorded::Replaced(url) => {
                (options.report)(&format!(
                    "{pull_request} is no longer the open one: the forge has {url} open for \"{branch}\", so EO records that instead."
                ));
                record_pull_request(
                    store,
                    &workspace,
                    item,
                    Some(&url),
                    &[format!(
                        "{key} already had a pull request open: {url}. It replaces {pull_request}."
                    )],
                )?;
                let adopted =
                    Attempt::Opened(format!("Adopted the pull request already open: {url}"));
                push_already_open(options, &workspace, item, &branch, &adopted, false).await
            }
            Recorded::Ended(target) => {
                open_new(options, &workspace, item, &branch, Some(target), false).await
            }
        };
    }
    open_new(options, &workspace, item, &branch, None, false).await
}

fn root_of(options: &OpenForItem<'_>) -> String {
    options
        .worktree_root
        .map_or_else(default_worktree_root, str::to_owned)
}

/// `OpenTarget`.
#[derive(Debug, Clone)]
struct OpenTarget {
    base_branch: String,
    base_ref: String,
    rebase: bool,
}

/// `SendTarget`'s escalation.
fn escalated(decision: &Value) -> Attempt {
    let options: Vec<String> = decision["choices"]
        .as_array()
        .map(|choices| {
            choices
                .iter()
                .filter_map(|choice| choice["key"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Attempt::Failed {
        reason: text(decision, "reason"),
        options: (!options.is_empty()).then_some(options),
    }
}

/// `openNew(db, workspace, item, branch, run, options, ended, adopted)`.
fn open_new<'a>(
    options: &'a OpenForItem<'a>,
    workspace: &'a Value,
    item: &'a Value,
    branch: &'a str,
    ended: Option<OpenTarget>,
    adopted: bool,
) -> Local<'a, Result<Attempt, String>> {
    Box::pin(async move {
        let store = options.store;
        let item_id = text(item, "id");
        let key = text(item, "key");
        let repo_path = config(workspace, "repoPath");
        let remote = config(workspace, "forgeRemote");
        (options.report)(&format!(
            "Opening a pull request for \"{branch}\" on {}.",
            config(workspace, "name")
        ));
        let only_adopt_open = ended.is_some();
        let target = match ended {
            Some(target) => target,
            None => match resolve_send_target(options, workspace, item).await? {
                Ok(target) => target,
                Err(escalation) => return Ok(escalation),
            },
        };
        (options.report)(&format!("It will open against \"{}\".", target.base_branch));

        if target.rebase {
            (options.report)(&format!(
                "A dependency has merged since this branch was cut, so it is being rebased onto {} first.",
                target.base_ref
            ));
            let fresh = get_item(store, &item_id)
                .map_err(thrown)?
                .unwrap_or_else(|| item.clone());
            let stacked_on = git_state_of(&fresh)
                .get("stackedOn")
                .cloned()
                .unwrap_or(Value::Null);
            let commit = stacked_on["commit"].as_str().map(str::to_owned);
            let from = match &commit {
                Some(commit) if git::is_ancestor(&repo_path, commit, branch).await => {
                    Some(commit.clone())
                }
                _ => None,
            };
            let worktree_path = worktree_path_for(&key, &root_of(options));
            let rebased = git::rebase_onto_base(
                &repo_path,
                branch,
                &target.base_ref,
                git::RebaseOptions {
                    worktree_path: Some(&worktree_path),
                    from: from.as_deref(),
                    signal: options.signal,
                },
            )
            .await;
            if let Err(refused) = rebased {
                return Ok(Attempt::failed(format!(
                    "EO could not rebase this branch onto `{}` before opening its pull request.\n\n{}",
                    target.base_ref, refused.error
                )));
            }
            if !stacked_on.is_null() {
                update_git(store, &item_id, &[("stackedOn", Value::Null)]).map_err(thrown)?;
            }
        }

        let (reviewers, inherited_from) = pull_request_reviewers(store, item, workspace)?;
        let facts = facts_for(store, &item_id, &target.base_branch)?;
        let runs = runs_of(store, &item_id)?;
        let agent_body = reviewer_body(&runs);
        let summary = implement_summary(&runs);
        let forge_kind = workspace["config"]["forgeKind"].as_str().map(str::to_owned);
        let template_path = workspace["config"]["forgeTemplatePath"]
            .as_str()
            .map(str::to_owned);
        let item_body = item["body"].as_str().map(str::to_owned);
        let hooks = ItemHooks {
            options,
            item,
            repo_path: &repo_path,
            remote: &remote,
            branch,
        };
        let result = open_pull_request(&OpenPullRequestInput {
            repo_path: &repo_path,
            branch,
            base_branch: &target.base_branch,
            base_ref: &target.base_ref,
            remote: &remote,
            forge_kind: forge_kind.as_deref(),
            draft: workspace["config"]["forgeDraft"] == true,
            template_path: template_path.as_deref(),
            agent_body: agent_body.as_deref(),
            implement_summary: summary.as_deref(),
            item_body: item_body.as_deref(),
            facts: &facts,
            signal: options.signal,
            only_adopt_open,
            reviewers: &reviewers,
            hooks: &hooks,
        })
        .await;

        if !result.ok {
            if result.diverged && git_state_of(item)["namedBranch"] != true {
                return diverged(store, item, &remote, branch, &target.base_ref);
            }
            if result.diverged
                && !adopted
                && adopt_remote_head(options, workspace, item, branch).await?
            {
                return open_new(
                    options,
                    workspace,
                    item,
                    branch,
                    only_adopt_open.then_some(target),
                    true,
                )
                .await;
            }
            return Ok(if result.final_ {
                Attempt::failed(result.error)
            } else {
                Attempt::Retryable(result.error)
            });
        }

        let url = result.url.clone().unwrap_or_default();
        (options.report)(&if result.adopted {
            format!(
                "The forge already had one open: {}",
                js_nullable(result.url.as_deref())
            )
        } else {
            format!("Created {}", js_nullable(result.url.as_deref()))
        });
        let fresh = get_item(store, &item_id)
            .map_err(thrown)?
            .unwrap_or_else(|| item.clone());
        if git_state_of(&fresh)["restacked"] == true {
            update_git(store, &item_id, &[("restacked", Value::Bool(false))]).map_err(thrown)?;
        }
        let shown = js_nullable(result.url.as_deref());
        let mut remarks = vec![if result.adopted {
            format!("{key} already had a pull request open: {shown}")
        } else {
            format!("Opened {shown}")
        }];
        if result.fallback_body {
            remarks.push("The description was not written by an agent — EO used the repository's template, or the implementer's summary, as it found them.".to_owned());
        }
        if let Some(ambiguous) = &result.ambiguous_templates {
            remarks.push(format!(
                "The repository has several templates and none is a default, so none was used: {}. Name one in Settings → Forge to pick.",
                ambiguous.join(", ")
            ));
        }
        record_pull_request(store, workspace, item, result.url.as_deref(), &remarks)?;
        if let Some(outcome) = &result.reviewers {
            report_reviewers(options, item, outcome, inherited_from.as_deref())?;
        }
        let _ = url;
        Ok(Attempt::Opened(if result.adopted {
            format!("Adopted the pull request already open: {shown}")
        } else {
            format!("Opened {shown}")
        }))
    })
}

/// `${url}` for a url that may be null.
fn js_nullable(url: Option<&str>) -> String {
    url.unwrap_or("null").to_owned()
}

/// `onPushed` and `onDiverged` as `openNew` answers them on its item.
struct ItemHooks<'a> {
    options: &'a OpenForItem<'a>,
    item: &'a Value,
    repo_path: &'a str,
    remote: &'a str,
    branch: &'a str,
}

impl PushHooks for ItemHooks<'_> {
    fn pushed<'a>(
        &'a self,
        commit: &'a str,
        destination: Option<&'a PushDestination>,
    ) -> Local<'a, ()> {
        Box::pin(async move {
            if let Err(error) = record_push(self.options.store, self.item, commit, destination) {
                eprintln!(
                    "[eo] the push of {} could not be recorded: {error}",
                    self.branch
                );
            }
        })
    }

    fn diverged(&self) -> Local<'_, OwnPushLease> {
        Box::pin(async move {
            lease_over_own_push(
                self.options,
                self.item,
                self.repo_path,
                self.remote,
                self.branch,
            )
            .await
            .unwrap_or(OwnPushLease::Refused)
        })
    }
}

/// `pullRequestReviewers(db, item, workspace)`: `effectiveReviewers(item, parent, default)`'s
/// value and where it came from (null: the item's own; `repository`; else the parent's key).
fn pull_request_reviewers(
    store: &Store,
    item: &Value,
    workspace: &Value,
) -> Result<(Vec<String>, Option<String>), String> {
    let names = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let own = git_state_of(item)
        .get("reviewers")
        .cloned()
        .unwrap_or(Value::Null);
    if !own.is_null() {
        return Ok((names(&own), None));
    }
    let parent = match item["parentId"].as_str() {
        Some(id) => get_item(store, id).map_err(thrown)?,
        None => None,
    };
    if let Some(parent) = parent {
        let inherited = git_state_of(&parent)
            .get("reviewers")
            .cloned()
            .unwrap_or(Value::Null);
        if !inherited.is_null() {
            return Ok((names(&inherited), Some(text(&parent, "key"))));
        }
    }
    Ok((
        names(&workspace["config"]["forgeReviewers"]),
        Some(REVIEWERS_FROM_REPOSITORY.to_owned()),
    ))
}

/// `REVIEWERS_FROM_REPOSITORY`.
const REVIEWERS_FROM_REPOSITORY: &str = "repository";

/// `reportReviewers(db, item, outcome, asked, onProgress)`.
fn report_reviewers(
    options: &OpenForItem<'_>,
    item: &Value,
    outcome: &ReviewerRequest,
    inherited_from: Option<&str>,
) -> Result<(), String> {
    if let Some(author) = &outcome.author {
        (options.report)(&format!(
            "Left {author} out of the reviewers: they opened the pull request, and a forge does not let its author review it."
        ));
    }
    if !outcome.requested.is_empty() {
        (options.report)(&format!(
            "Asked for review from {}.",
            outcome.requested.join(", ")
        ));
    }
    if outcome.refused.is_empty() {
        return Ok(());
    }
    let one = outcome.refused.len() == 1;
    let names: Vec<&str> = outcome
        .refused
        .iter()
        .map(|(reviewer, _)| reviewer.as_str())
        .collect();
    (options.report)(&format!(
        "The forge refused {}: {}.",
        if one { "a reviewer" } else { "some reviewers" },
        names.join(", ")
    ));
    let listed: Vec<String> = outcome
        .refused
        .iter()
        .map(|(reviewer, reason)| format!("- `{reviewer}`: {}", collapse_newlines(reason)))
        .collect();
    let key = text(item, "key");
    let correct = match inherited_from {
        Some(REVIEWERS_FROM_REPOSITORY) => {
            "correct the repository's default reviewers in Settings".to_owned()
        }
        None => format!("correct the reviewers set on {key}"),
        Some(parent) => format!("correct the reviewers set on {parent}"),
    };
    let body = [
        format!(
            "The pull request is open, but EO could not ask {} to review it:",
            if one {
                "this reviewer"
            } else {
                "these reviewers"
            }
        ),
        listed.join("\n"),
        format!("Ask them on the forge, or {correct}."),
    ]
    .join("\n\n");
    post_note(options.store, &text(item, "id"), &body).map_err(thrown)
}

/// `reason.replace(/\s*\n\s*/g, " ")`.
fn collapse_newlines(reason: &str) -> String {
    let mut out = String::new();
    let mut rest = reason;
    while let Some(at) = rest.find('\n') {
        let before = rest[..at].trim_end_matches(eo_js::is_js_whitespace);
        out.push_str(before);
        out.push(' ');
        rest = rest[at + 1..].trim_start_matches(eo_js::is_js_whitespace);
        // A run of whitespace holding several newlines is one match.
    }
    out.push_str(rest);
    out
}

/// `recordPullRequest(db, workspace, item, url, remarks)`.
fn record_pull_request(
    store: &Store,
    workspace: &Value,
    item: &Value,
    url: Option<&str>,
    remarks: &[String],
) -> Result<(), String> {
    let item_id = text(item, "id");
    update_git(
        store,
        &item_id,
        &[("pullRequest", url.map_or(Value::Null, |url| json!(url)))],
    )
    .map_err(thrown)?;
    post_note(store, &item_id, &remarks.join("\n\n")).map_err(thrown)?;
    let (jira_key, sync) = jira_state_of(item);
    if let (Some(_), true, Some(url)) = (jira_key, sync, url.filter(|url| !url.is_empty())) {
        enqueue_jira(
            store,
            &item_id,
            &text(workspace, "id"),
            "comment",
            &json!({ "authorType": "engine", "body": format!("Pull request: {url}") }),
        )
        .map_err(thrown)?;
    }
    Ok(())
}

/// `LISTED_PATHS`.
const LISTED_PATHS: usize = 50;

/// `uncommittedIn(worktreePath, onProgress)`: the paths `git status --porcelain` reports, or why
/// it could not say.
async fn uncommitted_in(worktree_path: &str, report: &dyn Fn(&str)) -> Result<Vec<String>, String> {
    if !std::path::Path::new(worktree_path).exists() {
        report(&format!(
            "There is no worktree at {worktree_path}, so there is nothing to check for uncommitted files."
        ));
        return Ok(Vec::new());
    }
    let status = match git::status_porcelain(worktree_path).await {
        Ok(status) => status,
        Err(error) => {
            report(&format!(
                "Could not read the status of {worktree_path}, so nothing will be pushed: {error}"
            ));
            return Err(error);
        }
    };
    let left = without_repository_index(&status);
    if left.is_empty() {
        report("The worktree has nothing uncommitted.");
        return Ok(Vec::new());
    }
    report(&format!(
        "The worktree has uncommitted changes, so nothing will be pushed:\n{left}"
    ));
    Ok(left.split('\n').map(path_of).collect())
}

/// `pathOf(line)`: the path on one porcelain line.
fn path_of(line: &str) -> String {
    let units: Vec<u16> = line.encode_utf16().collect();
    let from = if units.get(2) == Some(&u16::from(b' ')) {
        3
    } else {
        2
    };
    String::from_utf16_lossy(units.get(from..).unwrap_or_default())
}

fn uncommitted_note(branch: &str, paths: &[String]) -> String {
    let mut listed: Vec<String> = paths
        .iter()
        .take(LISTED_PATHS)
        .map(|path| format!("- `{path}`"))
        .collect();
    if paths.len() > LISTED_PATHS {
        listed.push(format!("- … and {} more", paths.len() - LISTED_PATHS));
    }
    [
        format!(
            "This ticket's worktree has uncommitted changes, so EO did not push `{branch}` or open a pull request for it."
        ),
        listed.join("\n"),
        "Each of these must be committed or removed before the pull request step can run.".to_owned(),
    ]
    .join("\n\n")
}

/// `pushAlreadyOpen(db, workspace, item, branch, alreadyOpen, run, options, adopted)`.
fn push_already_open<'a>(
    options: &'a OpenForItem<'a>,
    workspace: &'a Value,
    item: &'a Value,
    branch: &'a str,
    already_open: &'a Attempt,
    adopted: bool,
) -> Local<'a, Result<Attempt, String>> {
    Box::pin(async move {
        let store = options.store;
        let item_id = text(item, "id");
        let repo_path = config(workspace, "repoPath");
        let remote = config(workspace, "forgeRemote");
        if !git::branch_exists(&repo_path, branch).await {
            (options.report)(&format!(
                "The branch \"{branch}\" no longer exists locally, so there is nothing to push."
            ));
            return Ok(already_open.clone());
        }
        let fresh = get_item(store, &item_id)
            .map_err(thrown)?
            .unwrap_or_else(|| item.clone());
        let restacked = git_state_of(&fresh)["restacked"] == true;
        (options.report)(&if restacked {
            format!(
                "The pull request is already open and \"{branch}\" was restacked since it was last pushed, so pushing it to {remote}, over EO's own last push if the remote still holds it."
            )
        } else {
            format!("The pull request is already open, so pushing \"{branch}\" to {remote}.")
        });
        let (error, push_diverged) =
            match git::push_branch(&repo_path, &remote, branch, None, options.signal).await {
                PushOutcome::Pushed {
                    updated,
                    destination,
                } => {
                    if let Some(commit) = updated {
                        record_push(store, item, &commit, destination.as_ref())?;
                    }
                    if restacked {
                        update_git(store, &item_id, &[("restacked", Value::Bool(false))])
                            .map_err(thrown)?;
                    }
                    return Ok(already_open.clone());
                }
                PushOutcome::Refused {
                    error, diverged, ..
                } => (error, diverged),
            };
        let classified = classify_forge_error(&error);
        if classified.diverged && push_diverged {
            match lease_over_own_push(options, item, &repo_path, &remote, branch).await? {
                OwnPushLease::Pushed => {
                    if restacked {
                        update_git(store, &item_id, &[("restacked", Value::Bool(false))])
                            .map_err(thrown)?;
                    }
                    return Ok(already_open.clone());
                }
                OwnPushLease::Failed(error) => {
                    let failed = classify_forge_error(&error);
                    return Ok(if failed.final_ {
                        Attempt::failed(failed.message)
                    } else {
                        Attempt::Retryable(failed.message)
                    });
                }
                OwnPushLease::Refused => {}
            }
        }
        if classified.diverged && git_state_of(item)["namedBranch"] != true {
            return match resolve_send_target(options, workspace, item).await? {
                Err(escalation) => Ok(escalation),
                Ok(target) => diverged(store, item, &remote, branch, &target.base_ref),
            };
        }
        if classified.diverged
            && !adopted
            && adopt_remote_head(options, workspace, item, branch).await?
        {
            return push_already_open(options, workspace, item, branch, already_open, true).await;
        }
        Ok(if classified.final_ {
            Attempt::failed(classified.message)
        } else {
            Attempt::Retryable(classified.message)
        })
    })
}

/// `recordPush(db, item, commit, destination)`.
fn record_push(
    store: &Store,
    item: &Value,
    commit: &str,
    destination: Option<&PushDestination>,
) -> Result<(), String> {
    update_git(
        store,
        &text(item, "id"),
        &[(
            "pushedHead",
            json!({ "commit": commit, "pushUrl": destination.map(|destination| destination.fingerprint.clone()) }),
        )],
    )
    .map_err(thrown)
}

/// `leaseOverOwnPush(db, item, repoPath, remote, branch, options)` (EO-910).
async fn lease_over_own_push(
    options: &OpenForItem<'_>,
    item: &Value,
    repo_path: &str,
    remote: &str,
    branch: &str,
) -> Result<OwnPushLease, String> {
    let store = options.store;
    let item_id = text(item, "id");
    let fresh = get_item(store, &item_id)
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let state = git_state_of(&fresh);
    let recorded = state.get("pushedHead").cloned().unwrap_or(Value::Null);
    let (Some(commit), Some(push_url)) =
        (recorded["commit"].as_str(), recorded["pushUrl"].as_str())
    else {
        return Ok(OwnPushLease::Refused);
    };
    if state["namedBranch"] == true {
        return Ok(OwnPushLease::Refused);
    }
    (options.report)(&format!(
        "\"{branch}\" was rejected as diverged, so pushing it to {remote} over the commit EO last pushed for {}, with --force-with-lease, if the remote still holds it.",
        text(item, "key")
    ));
    let lease = PushLease {
        commit: commit.to_owned(),
        destination: push_url.to_owned(),
    };
    let updated =
        match git::push_branch(repo_path, remote, branch, Some(&lease), options.signal).await {
            PushOutcome::Refused {
                lease_refused: true,
                ..
            } => return Ok(OwnPushLease::Refused),
            PushOutcome::Refused { error, .. } => return Ok(OwnPushLease::Failed(error)),
            PushOutcome::Pushed { updated: None, .. } => return Ok(OwnPushLease::Refused),
            PushOutcome::Pushed {
                updated: Some(updated),
                destination,
            } => {
                record_push(store, item, &updated, destination.as_ref())?;
                updated
            }
        };
    post_note(
        store,
        &item_id,
        &format!(
            "The branch had been rewritten since EO last pushed it, so EO pushed it over its own last push: `{branch}` on `{remote}` held `{commit}`, which EO pushed for this ticket, and now holds `{updated}`. The push used `--force-with-lease={branch}:{commit}`, so anything else on the remote branch would have been refused rather than overwritten."
        ),
    )
    .map_err(thrown)?;
    Ok(OwnPushLease::Pushed)
}

/// `adoptRemoteHead(db, workspace, item, branch, options)` (EO-756): the remote's tip of a named
/// branch with nothing of EO's on it, taken; whether it was.
async fn adopt_remote_head(
    options: &OpenForItem<'_>,
    workspace: &Value,
    item: &Value,
    branch: &str,
) -> Result<bool, String> {
    let store = options.store;
    let item_id = text(item, "id");
    let repo_path = config(workspace, "repoPath");
    let remote = config(workspace, "forgeRemote");
    let fresh = get_item(store, &item_id)
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let state = git_state_of(&fresh);
    let Some(attached_at) = git_text(&state, "attachedAt") else {
        return Ok(false);
    };
    if state["namedBranch"] != true {
        return Ok(false);
    }
    let worktree_path = worktree_path_for(&text(item, "key"), &root_of(options));
    if !std::path::Path::new(&worktree_path).exists() {
        return Ok(false);
    }
    let head = git::run(&["symbolic-ref", "--quiet", "HEAD"], &worktree_path).await;
    if head.ok() != Some(format!("refs/heads/{branch}")) {
        return Ok(false);
    }
    let Ok(local) = git::run(
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
        &worktree_path,
    )
    .await
    else {
        return Ok(false);
    };
    let short = |commit: &str| crate::workspace::stack_target::utf16_prefix(commit, 12);
    if local != attached_at {
        (options.report)(&format!(
            "\"{branch}\" has commits since EO checked it out at {}, so EO will not move it to the remote's.",
            short(&attached_at)
        ));
        return Ok(false);
    }
    match git::status_porcelain(&worktree_path).await {
        Ok(status) if without_repository_index(&status).is_empty() => {}
        _ => return Ok(false),
    }
    let tracking = format!("refs/remotes/{remote}/{branch}");
    if let Err(error) = git::git(
        &[
            "fetch",
            "--no-tags",
            &remote,
            &format!("+refs/heads/{branch}:{tracking}"),
        ],
        &repo_path,
        &GitOptions::network(options.signal),
    )
    .await
    {
        (options.report)(&format!(
            "Could not fetch \"{branch}\" from {remote} to see where it has moved: {error}"
        ));
        return Ok(false);
    }
    let theirs = match git::run(
        &["rev-parse", "--verify", &format!("{tracking}^{{commit}}")],
        &repo_path,
    )
    .await
    {
        Ok(theirs) if !theirs.is_empty() && theirs != attached_at => theirs,
        _ => return Ok(false),
    };
    if let Err(error) = git::run(&["reset", "--keep", &theirs], &worktree_path).await {
        (options.report)(&format!(
            "Could not move \"{branch}\" to {}: {error}",
            short(&theirs)
        ));
        return Ok(false);
    }
    update_git(store, &item_id, &[("attachedAt", json!(theirs))]).map_err(thrown)?;
    post_note(
        store,
        &item_id,
        &format!(
            "`{branch}` moved on `{remote}` since EO checked it out, from `{attached_at}` to `{theirs}`, and nothing had been committed on it locally since. So EO moved the local branch to `{theirs}` and carried on; only commits after it count as this ticket's work."
        ),
    )
    .map_err(thrown)?;
    (options.report)(&format!(
        "\"{branch}\" moved on {remote} from {} to {} with nothing of EO's on it, so EO took the remote's.",
        short(&attached_at),
        short(&theirs)
    ));
    Ok(true)
}

/// `RecordedPullRequest`.
enum Recorded {
    StillOpen,
    Replaced(String),
    Ended(OpenTarget),
    Settled(Attempt),
}

/// `recordedPullRequestEnded(db, workspace, item, branch, pullRequest, run, options)` (EO-445).
async fn recorded_pull_request_ended(
    options: &OpenForItem<'_>,
    workspace: &Value,
    item: &Value,
    branch: &str,
    pull_request: &str,
) -> Result<Recorded, String> {
    let repo_path = config(workspace, "repoPath");
    let remote = config(workspace, "forgeRemote");
    if !git::branch_exists(&repo_path, branch).await {
        return Ok(Recorded::StillOpen);
    }
    let forge_kind = workspace["config"]["forgeKind"].as_str();
    let found = forge_pull_request_state(&MergeStateInput {
        repo_path: &repo_path,
        branch,
        base_branch: "",
        remote: &remote,
        forge_kind,
        signal: options.signal,
    })
    .await;
    let Some((url, state)) = found else {
        (options.report)(&format!(
            "The forge did not say whether {pull_request} is still open, so it is treated as open."
        ));
        return Ok(Recorded::StillOpen);
    };
    if state == crate::workspace::merge_state::MergeState::Open {
        return Ok(if same_url(&url, pull_request) {
            Recorded::StillOpen
        } else {
            Recorded::Replaced(url)
        });
    }
    let word = state.word();
    let target = match resolve_send_target(options, workspace, item).await? {
        Ok(target) => target,
        Err(escalation) => return Ok(Recorded::Settled(escalation)),
    };
    let count = match git::commits_ahead(&repo_path, &target.base_ref, branch).await {
        Ok(count) => count,
        Err(error) => {
            return Ok(Recorded::Settled(Attempt::Retryable(format!(
                "{pull_request} is {word}, and EO could not count what `{branch}` has beyond `{}`, so it did not open another: {}",
                target.base_ref,
                git::code_span(&error)
            ))));
        }
    };
    if count == 0.0 {
        (options.report)(&format!(
            "{pull_request} is {word}, and \"{branch}\" has nothing {} lacks, so there is no new pull request to open.",
            target.base_ref
        ));
        let already_open = Attempt::Opened(format!("Already open: {pull_request}"));
        let outcome =
            push_already_open(options, workspace, item, branch, &already_open, false).await?;
        return Ok(Recorded::Settled(outcome));
    }
    (options.report)(&format!(
        "{pull_request} is {word}, and \"{branch}\" has {} {} {} lacks, so a new pull request is being opened.",
        eo_js::number_to_string(count),
        if count == 1.0 { "commit" } else { "commits" },
        target.base_ref
    ));
    Ok(Recorded::Ended(target))
}

/// `sameUrl(a, b)`.
fn same_url(a: &str, b: &str) -> bool {
    let normal = |url: &str| {
        eo_core::ported::js_trim(url)
            .trim_end_matches('/')
            .to_lowercase()
    };
    normal(a) == normal(b)
}

/// `diverged(db, item, remote, branch, baseRef)`.
fn diverged(
    store: &Store,
    item: &Value,
    remote: &str,
    branch: &str,
    base_ref: &str,
) -> Result<Attempt, String> {
    let body = [
        format!(
            "The remote branch has diverged: `{branch}` on `{remote}` holds commits the local branch does not, so the push was rejected. EO did not force-push."
        ),
        [
            format!("- Remote: `{remote}`"),
            format!("- Branch: `{branch}`"),
            format!("- Base ref the pull request targets: `{base_ref}`"),
        ]
        .join("\n"),
        "Nothing was pushed and no pull request was opened or updated. The local branch has to be reconciled with the remote one before this step can run again.".to_owned(),
    ]
    .join("\n\n");
    post_note(store, &text(item, "id"), &body).map_err(thrown)?;
    Ok(Attempt::RemoteDiverged(format!(
        "`{branch}` has diverged from `{remote}/{branch}`, and EO did not force-push."
    )))
}

/// `listRunsForItem(db, itemId)`.
fn runs_of(store: &Store, item_id: &str) -> Result<Vec<Value>, String> {
    store
        .read(|connection| eo_core::core::repo::runs::list_runs_for_item(connection, item_id, None))
        .map_err(thrown)
}

/// `latestSucceeded(db, itemId, action)`: by `startedAt`, newest first, then by id.
fn latest_succeeded<'a>(runs: &'a [Value], action: &str) -> Option<&'a Value> {
    let started = |run: &Value| run["startedAt"].as_f64().unwrap_or(0.0);
    runs.iter()
        .filter(|run| run["action"] == action && run["status"] == "succeeded")
        .max_by(|a, b| {
            started(a)
                .partial_cmp(&started(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| text(a, "id").cmp(&text(b, "id")))
        })
}

/// `parsedOf(result)`.
fn parsed_of(result: &Value) -> Option<&serde_json::Map<String, Value>> {
    result.as_object()?.get("parsed")?.as_object()
}

/// `reviewerBody(db, itemId)`.
fn reviewer_body(runs: &[Value]) -> Option<String> {
    let review = latest_succeeded(runs, "review")?;
    let body = parsed_of(&review["result"])?
        .get("pull_request_body")?
        .as_str()?;
    (!eo_core::ported::js_trim(body).is_empty()).then(|| body.to_owned())
}

/// `implementSummary(db, itemId)`.
fn implement_summary(runs: &[Value]) -> Option<String> {
    let implement = latest_succeeded(runs, "implement")?;
    let summary = parsed_of(&implement["result"])?.get("summary")?.as_str()?;
    (!eo_core::ported::js_trim(summary).is_empty()).then(|| summary.to_owned())
}

/// `factsFor(db, itemId, baseBranch)`.
fn facts_for(store: &Store, item_id: &str, base_branch: &str) -> Result<PullRequestFacts, String> {
    let item = get_item(store, item_id)
        .map_err(thrown)?
        .ok_or_else(|| format!("item {item_id} not found"))?;
    let runs = runs_of(store, item_id)?;
    let steps = latest_succeeded(&runs, "implement")
        .and_then(|run| run["verification"]["steps"].as_array().cloned())
        .unwrap_or_default();
    let jira_base = jira_base_url_for(store, item["projectId"].as_str())?;
    let (issue_key, _) = jira_state_of(&item);
    let criteria = item["spec"]["acceptance_criteria"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let name = work_name_for(store, &item).map_err(thrown)?;
    Ok(PullRequestFacts {
        item_key: text(&item, "key"),
        item_title: text(&item, "title"),
        branch: git_text(&git_state_of(&item), "branch").unwrap_or_default(),
        base_branch: base_branch.to_owned(),
        acceptance_criteria: criteria,
        checks: steps
            .iter()
            .filter_map(|step| {
                let name = step["name"].as_str()?;
                Some((
                    name.to_owned(),
                    step["ok"] == true,
                    crate::workspace::verify::is_skipped_step(step),
                ))
            })
            .collect(),
        jira_url: match (&issue_key, &jira_base) {
            (Some(key), Some(base)) if !key.is_empty() && !base.is_empty() => {
                Some(format!("{base}/browse/{key}"))
            }
            _ => None,
        },
        jira_key: issue_key,
        reference: (name.kind == WorkNameKind::Reference).then_some(name.value),
    })
}

/// `jiraBaseUrlFor(db, projectId)`: the project's Jira binding's connection's site.
fn jira_base_url_for(store: &Store, project_id: Option<&str>) -> Result<Option<String>, String> {
    let Some(project_id) = project_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    store
        .read(|connection| {
            let config: Option<String> = connection
                .query_row(
                    "SELECT config FROM connector_bindings WHERE (connector_bindings.project_id = ?1 AND connector_bindings.connector = 'jira')",
                    [project_id],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            let connection_id = config
                .and_then(|config| serde_json::from_str::<Value>(&config).ok())
                .and_then(|config| config["connectionId"].as_str().map(str::to_owned))
                .filter(|id| !id.is_empty());
            let Some(connection_id) = connection_id else {
                return Ok(None);
            };
            connection
                .query_row("SELECT base_url FROM jira_connections WHERE jira_connections.id = ?1", [&connection_id], |row| {
                    row.get::<_, Option<String>>(0)
                })
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })
        })
        .map_err(thrown)
}

/// `item_deps` rows: `(item, depends on, wait)`, an unknown rule read as `finished`.
fn edges(store: &Store, item_id: Option<&str>) -> Outcome<Vec<(String, String, String)>> {
    store.read(|connection| {
        let sql = match item_id {
            Some(_) => {
                "SELECT item_id, depends_on_id, wait FROM item_deps WHERE item_deps.item_id = ?1"
            }
            None => "SELECT item_id, depends_on_id, wait FROM item_deps",
        };
        let mut statement = connection.prepare(sql)?;
        let read = |row: &rusqlite::Row<'_>| {
            let wait: Option<String> = row.get(2)?;
            let wait = wait
                .filter(|wait| ["finished", "reached", "none"].contains(&wait.as_str()))
                .unwrap_or_else(|| "finished".to_owned());
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, wait))
        };
        let rows = match item_id {
            Some(id) => statement
                .query_map([id], read)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            None => statement
                .query_map([], read)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        };
        Ok(rows)
    })
}

/// `stackDecisionFor(db, workspace, item, run, signal)`: the decision, and whether any dependency
/// could stack.
async fn stack_decision_for(
    options: &OpenForItem<'_>,
    workspace: &Value,
    item: &Value,
) -> Result<(Value, usize), String> {
    let store = options.store;
    let all: Vec<(String, String)> = edges(store, None)
        .map_err(thrown)?
        .into_iter()
        .map(|(from, to, _)| (from, to))
        .collect();
    let state = git_state_of(item);
    let named = !state["baseBranch"].is_null() || state["namedBranch"] == true;
    let mut stackable = Vec::new();
    let direct = if named {
        Vec::new()
    } else {
        edges(store, Some(&text(item, "id"))).map_err(thrown)?
    };
    let repo_path = config(workspace, "repoPath");
    for (_, depends_on, wait) in direct {
        let Some(dependency) = get_item(store, &depends_on).map_err(thrown)? else {
            continue;
        };
        if !stacks_on(item, &dependency, &wait)? {
            continue;
        }
        let merge_state = match git_text(&git_state_of(&dependency), "branch")
            .filter(|branch| !branch.is_empty())
        {
            Some(branch) => resolve_merge_state(&MergeStateInput {
                repo_path: &repo_path,
                branch: &branch,
                base_branch: &config(workspace, "baseBranch"),
                remote: &config(workspace, "forgeRemote"),
                forge_kind: workspace["config"]["forgeKind"].as_str(),
                signal: options.signal,
            })
            .await
            .word(),
            None => "open",
        };
        let branch = item_branch_name(store, &dependency).await.map_err(thrown)?;
        let closure = dependency_closure(&all, &text(&dependency, "id"));
        stackable.push(json!({
            "item": dependency,
            "branch": branch,
            "mergeState": merge_state,
            "dependsOn": closure,
            "wait": wait,
        }));
    }
    let decision = resolve_stack_target_with_answer(store, item, &stackable, &repo_path).await?;
    Ok((decision, stackable.len()))
}

/// `resolveSendTarget(db, workspace, item, run, signal)`: where this send opens against, or the
/// escalation.
async fn resolve_send_target(
    options: &OpenForItem<'_>,
    workspace: &Value,
    item: &Value,
) -> Result<Result<OpenTarget, Attempt>, String> {
    let (decision, stackable) = stack_decision_for(options, workspace, item).await?;
    let named_branch = git_state_of(item)["namedBranch"] == true;
    let kind = decision["kind"].as_str().unwrap_or_default().to_owned();
    if kind == "escalate" {
        return Ok(Err(escalated(&decision)));
    }
    let base_ref = match base_ref_for(&decision, workspace, options.signal).await {
        Ok(base_ref) => base_ref,
        Err(reason) => return Ok(Err(Attempt::failed(reason))),
    };
    if kind == "branch" || kind == "named-base" {
        return Ok(Ok(OpenTarget {
            base_branch: text(&decision, "branch"),
            base_ref,
            rebase: false,
        }));
    }
    if kind == "stack" {
        let dependency = &decision["dependency"];
        let Some(stacked_on) =
            git_text(&git_state_of(dependency), "branch").filter(|branch| !branch.is_empty())
        else {
            return Ok(Err(Attempt::failed(format!(
                "{} has no branch recorded, so EO cannot stack {} on it.",
                text(dependency, "key"),
                text(item, "key")
            ))));
        };
        return Ok(Ok(OpenTarget {
            base_branch: stacked_on,
            base_ref,
            rebase: false,
        }));
    }
    Ok(Ok(OpenTarget {
        base_branch: config(workspace, "baseBranch"),
        base_ref,
        rebase: stackable > 0 && !named_branch,
    }))
}

/// `pullRequestTargetBranch(db, item)` (EO-709, rust/W8.md P2b): the branch the item's pull request
/// is, or will be, opened against, or null where there is none to name — no git workspace, or a
/// stacking question EO would ask a person. Decided by the stack decision opening goes by, asking
/// the forge about each unmerged same-feature dependency as opening does.
pub async fn pull_request_target_branch(
    store: &Store,
    item: &Value,
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    let workspace = match item["workspaceId"].as_str() {
        Some(id) => get_git_workspace(store, id).map_err(thrown)?,
        None => None,
    };
    let Some(workspace) = workspace else {
        return Ok(Value::Null);
    };
    let options = OpenForItem {
        store,
        worktree_root: None,
        report: &|_| {},
        signal,
    };
    let (decision, _) = stack_decision_for(&options, &workspace, item).await?;
    Ok(match decision["kind"].as_str() {
        Some("escalate") => Value::Null,
        Some("branch" | "named-base") => decision["branch"].clone(),
        Some("stack") => git_state_of(&decision["dependency"])
            .get("branch")
            .cloned()
            .unwrap_or(Value::Null),
        _ => workspace["config"]["baseBranch"].clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_readings_are_the_typescripts() {
        assert_eq!(path_of("M outbox.ts"), "outbox.ts");
        assert_eq!(path_of("?? new.ts"), "new.ts");
        assert_eq!(collapse_newlines("a  \n  b\n\nc"), "a b c");
        assert!(same_url("https://x/Pull/7/ ", "https://x/pull/7"));
    }
}
