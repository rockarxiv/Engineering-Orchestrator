//! What a run on the git kind is held to and what it produced (EO-297, EO-299; rust/W8.md P1b):
//! `gitKind.ts`' `verifiers` — `implement` (the implementation verified against the branch, the
//! tree clean, nothing borrowed from another ticket's unmerged work, commit messages naming only
//! the Reference), `review` (no check, the branch's commit recorded, EO-930) and
//! `plan_comment_response` (the tree untouched, every comment awaiting a plan planned for, EO-760)
//! — and `artifacts`, the branch's diff over the range the check measured. With `branchHead.ts`'
//! `recordBranchHead` and `commitNaming.ts`' `commitNamingCheck`.
//!
//! Each is the engine checking for itself what an agent claimed (invariant 5): what the run said
//! is read only where the check is of the answer's own shape (a plan's coverage).

use eo_core::core::store::Store;
use serde_json::{Map, Value, json};

use super::borrowed::{BorrowedFile, borrowed_from_siblings};
use super::git;
use super::git_kind::{PLAN_ROUND_REFS, answer_of, planning_round};
use super::implementation_verifier::{Verified, verified_range, verify_item_implementation};
use super::remote_ref::{RemoteRefResolution, resolve_remote_ref};
use super::stack_target::utf16_prefix;
use super::state::{config_text, get_git_workspace, get_item, step_for_item};
use super::verify::{VerifyOptions, not_checked_steps};
use super::work_name::item_branch_name;
use super::worktrees::without_repository_index;

/// `PLAN_COMMENT_RESPONSE_ACTION`.
const PLAN_COMMENT_RESPONSE_ACTION: &str = "plan_comment_response";
/// `WATCH_PULL_REQUEST_ACTION`.
const WATCH_PULL_REQUEST_ACTION: &str = "watch_pull_request";
/// `PLANNING_ANSWERS`.
const PLANNING_ANSWERS: [&str; 2] = ["others_commented", "changes_requested"];
/// `BRANCH_HEAD_EVENT`.
pub const BRANCH_HEAD_EVENT: &str = "branch_head";

fn thrown(thrown: eo_core::core::store::Thrown) -> String {
    thrown.0
}

/// A `Check`, its fields in the order the TypeScript writes them.
fn check(key: &str, passed: bool, blocks: Option<bool>, describes: String) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("key".into(), json!(key));
    fields.insert("passed".into(), json!(passed));
    if let Some(blocks) = blocks {
        fields.insert("blocks".into(), json!(blocks));
    }
    fields.insert("describes".into(), json!(describes));
    fields
}

fn with_comment(mut fields: Map<String, Value>, comment: String) -> Map<String, Value> {
    fields.insert("comment".into(), json!(comment));
    fields
}

/// The run a verifier is asked about, as `coreLoop.ts`' `kinds.verify` builds its `VerifiableRun`.
pub struct VerifiableRun<'a> {
    pub id: &'a str,
    pub action: &'a str,
    pub pack_action: bool,
    pub cwd: &'a str,
    /// The item's own workspace, as the TypeScript's `VerifiableRun.workspace.workspaceId`.
    pub workspace_id: Option<&'a str>,
    pub result: &'a Value,
    pub escalated: bool,
}

/// The git kind's verifiers, where it is asked from.
pub struct Verifiers<'a> {
    pub store: &'a Store,
    pub worktree_root: Option<&'a str>,
    pub options: VerifyOptions,
}

impl Verifiers<'_> {
    /// `verifyRun(kind, item, run)`: the verifier for the run's action, or none.
    pub async fn verify(
        &self,
        item: &Value,
        run: &VerifiableRun<'_>,
    ) -> Result<Vec<Value>, String> {
        let checks = match run.action {
            "implement" => self.implement(item, run).await?,
            "review" => self.review(item, run).await?,
            PLAN_COMMENT_RESPONSE_ACTION => self.plan(item, run).await?,
            _ => Vec::new(),
        };
        Ok(checks.into_iter().map(Value::Object).collect())
    }

    /// The `implement` verifier: the implementation, then what is reported beside it.
    async fn implement(
        &self,
        item: &Value,
        run: &VerifiableRun<'_>,
    ) -> Result<Vec<Map<String, Value>>, String> {
        if !run.pack_action {
            return Ok(Vec::new());
        }
        if run.escalated {
            return Ok(clean_tree_check(self.store, item, run.cwd)
                .await?
                .into_iter()
                .collect());
        }
        let verified =
            verify_item_implementation(self.store, self.worktree_root, &self.options, item).await?;
        let implementation = match &verified {
            Verified::Passed(verification) => {
                let mut fields = check(
                    "implementation",
                    true,
                    Some(true),
                    describe_verified(verification.as_ref()),
                );
                if let Some(verification) = verification {
                    fields.insert("evidence".into(), verification.clone());
                }
                fields
            }
            Verified::Failed {
                reason,
                comment,
                verification,
            } => {
                let mut fields = check("implementation", false, Some(true), reason.clone());
                if let Some(comment) = comment.as_ref().filter(|comment| !comment.is_empty()) {
                    fields.insert("comment".into(), json!(comment));
                }
                if let Some(verification) = verification {
                    fields.insert("evidence".into(), verification.clone());
                }
                return Ok(vec![fields]);
            }
        };
        record_branch_head(self.store, item, run.id).await?;
        let mut checks = vec![implementation];
        let Verified::Passed(verification) = &verified else {
            return Ok(checks);
        };
        let clean = verification
            .as_ref()
            .and_then(|verification| verification["steps"].as_array())
            .is_some_and(|steps| steps.iter().any(|step| step["name"] == "clean"));
        let key = item["key"].as_str().unwrap_or_default();
        if clean {
            checks.push(check(
                "clean-tree",
                true,
                None,
                format!("Nothing was left uncommitted in {key}'s worktree."),
            ));
        }
        checks.push(self.borrowed_check(item, run).await?);
        let current = get_item(self.store, item["id"].as_str().unwrap_or_default())
            .map_err(thrown)?
            .unwrap_or_else(|| item.clone());
        let range = verified_range(self.store, self.worktree_root, item).await?;
        if let Some(naming) = commit_naming_check(self.store, &current, range.as_ref()).await? {
            checks.push(naming);
        }
        Ok(checks)
    }

    /// `borrowedCheck(db, item, prepared, worktreeRoot)`.
    async fn borrowed_check(
        &self,
        item: &Value,
        run: &VerifiableRun<'_>,
    ) -> Result<Map<String, Value>, String> {
        let workspace = match run.workspace_id {
            Some(id) => get_git_workspace(self.store, id).map_err(thrown)?,
            None => None,
        };
        let Some(workspace) = workspace else {
            return Ok(borrowed_files_check(&[]));
        };
        let borrowed = borrowed_from_siblings(
            run.cwd,
            item["key"].as_str().unwrap_or_default(),
            &config_text(&workspace, "baseBranch"),
            self.worktree_root,
        )
        .await;
        Ok(borrowed_files_check(&borrowed))
    }

    /// The `review` verifier: nothing checked, the branch's commit recorded as the run ends (EO-930).
    async fn review(
        &self,
        item: &Value,
        run: &VerifiableRun<'_>,
    ) -> Result<Vec<Map<String, Value>>, String> {
        if !run.pack_action || run.escalated {
            return Ok(Vec::new());
        }
        record_branch_head(self.store, item, run.id).await?;
        Ok(Vec::new())
    }

    /// The `plan_comment_response` verifier (EO-760).
    async fn plan(
        &self,
        item: &Value,
        run: &VerifiableRun<'_>,
    ) -> Result<Vec<Map<String, Value>>, String> {
        if !run.pack_action {
            return Ok(Vec::new());
        }
        let untouched = untouched_tree_check(self.store, item, run.cwd).await?;
        if run.escalated || untouched["passed"] != true {
            return Ok(vec![untouched]);
        }
        let coverage = plan_coverage_check(self.store, item, run.result)?;
        Ok(vec![untouched, coverage])
    }
}

/// `describeVerified(verification)`.
pub fn describe_verified(verification: Option<&Value>) -> String {
    let Some(verification) = verification else {
        return "Nothing was checked: this ticket has no repository to check against.".into();
    };
    let ran: Vec<&str> = verification["steps"]
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .filter(|step| step["skipped"] != true)
                .filter_map(|step| step["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let not_checked = not_checked_steps(verification);
    let checked = format!(
        "Checked the branch — {} — and every step passed.",
        ran.join(", ")
    );
    if not_checked.is_empty() {
        checked
    } else {
        format!(
            "{checked} Not checked, because no command is configured: {}.",
            not_checked.join(", ")
        )
    }
}

/// `borrowedFilesCheck(borrowed)`.
pub fn borrowed_files_check(borrowed: &[BorrowedFile]) -> Map<String, Value> {
    if borrowed.is_empty() {
        return check(
            "borrowed-files",
            true,
            None,
            "No file on this branch is byte-identical to another ticket's unmerged work.".into(),
        );
    }
    let mut sources: Vec<&str> = Vec::new();
    for file in borrowed {
        if !sources.contains(&file.from_item_key.as_str()) {
            sources.push(&file.from_item_key);
        }
    }
    let (count, verb) = if borrowed.len() == 1 {
        ("A file".to_owned(), "is")
    } else {
        (format!("{} files", borrowed.len()), "are")
    };
    let sources = sources.join(", ");
    let listed = borrowed
        .iter()
        .map(|file| format!("- {} (from {})", file.path, file.from_item_key))
        .collect::<Vec<_>>()
        .join("\n");
    with_comment(
        check(
            "borrowed-files",
            false,
            None,
            format!("{count} on this branch {verb} byte-identical to {sources}'s unmerged work."),
        ),
        format!(
            "{count} on this branch {verb} byte-identical to {sources}'s working copy:\n{listed}\n\nThat work is not merged and may still change or be dropped. Copying across repositories is sometimes the only option — but if this outlives what it was copied from, it is now the only copy, and nobody decided that."
        ),
    )
}

/// `cleanTreeCheck(db, item, workspace, readStatus)`: plan mode's bargain held (KAN-18), or none
/// where nobody asked.
async fn clean_tree_check(
    store: &Store,
    item: &Value,
    cwd: &str,
) -> Result<Option<Map<String, Value>>, String> {
    if item["projectId"].is_null() || item["stepId"].is_null() {
        return Ok(None);
    }
    let plan_mode = step_for_item(store, item)
        .map_err(thrown)?
        .is_some_and(|step| step["planMode"] == true);
    if !plan_mode {
        return Ok(None);
    }
    let key = item["key"].as_str().unwrap_or_default();
    let status = git::status_porcelain(cwd).await;
    let status = match status {
        Ok(status) if !status.is_empty() => status,
        _ => {
            return Ok(Some(check(
                "clean-tree",
                true,
                None,
                format!("{key}'s worktree was left alone, which is what plan mode asked for."),
            )));
        }
    };
    Ok(Some(with_comment(
        check(
            "clean-tree",
            false,
            None,
            format!(
                "This run was asked to propose without changing anything, and {key}'s worktree is not clean."
            ),
        ),
        format!(
            "This project is in plan mode, so this run was asked to propose without changing anything — but its worktree is not clean.\n\nUncommitted changes in the worktree:\n\n```\n{}\n```\n\nNothing has been discarded. Read the plan above with this in mind: what is described may not be all that was done.",
            eo_core::ported::js_trim(&status)
        ),
    )))
}

/// `untouchedTreeCheck(db, item, workspace, readStatus)`: a planning run left the worktree and the
/// branch as it found them (EO-760); it fails closed.
async fn untouched_tree_check(
    store: &Store,
    item: &Value,
    cwd: &str,
) -> Result<Map<String, Value>, String> {
    let key = item["key"].as_str().unwrap_or_default();
    let unreadable = |why: String| {
        with_comment(
            check(
                "untouched-tree",
                false,
                Some(true),
                format!(
                    "EO could not read whether this planning run left {key}'s worktree as it found it: {why}"
                ),
            ),
            format!(
                "This run was asked to plan a response to the pull request comments and change nothing, and EO could not confirm that it did: {why} So the run failed, and its plan was not posted."
            ),
        )
    };
    let status = match git::status_porcelain(cwd).await {
        Ok(status) => status,
        Err(error) => return Ok(unreadable(error)),
    };
    let changes = without_repository_index(&status);
    let Some(round) =
        planning_round(store, item["id"].as_str().unwrap_or_default()).map_err(thrown)?
    else {
        return Ok(unreadable(format!(
            "{key} is in no planning round, so there is no commit the plan was to leave the branch on."
        )));
    };
    let reference = format!("{PLAN_ROUND_REFS}{round}");
    let start = git::run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        cwd,
    )
    .await;
    let start = match start {
        Ok(start) if !start.is_empty() => start,
        _ => {
            return Ok(unreadable(format!(
                "the commit this planning round started on was not recorded in the worktree (`{reference}`), so commits made during it cannot be told apart."
            )));
        }
    };
    let head = match git::run(&["rev-parse", "--verify", "HEAD^{commit}"], cwd).await {
        Ok(head) if !head.is_empty() => head,
        Ok(_) => return Ok(unreadable("the worktree has no `HEAD` commit.".into())),
        Err(error) => return Ok(unreadable(error)),
    };
    let moved = head != start;
    if changes.is_empty() && !moved {
        return Ok(check(
            "untouched-tree",
            true,
            Some(true),
            format!("This planning run left {key}'s worktree as it found it."),
        ));
    }
    let was = utf16_prefix(&start, 12);
    let is = utf16_prefix(&head, 12);
    let mut sections: Vec<String> = Vec::new();
    if moved {
        let added = git::run(&["log", "--oneline", &format!("{start}..{head}")], cwd).await;
        let removed = git::run(&["log", "--oneline", &format!("{head}..{start}")], cwd).await;
        sections.push(format!(
            "The branch was on {was} when this planning round started, and it is on {is} now."
        ));
        if let Ok(added) = added.as_ref().map(String::as_str)
            && !added.is_empty()
        {
            sections.push(format!(
                "Commits added since the round started:\n\n```\n{added}\n```"
            ));
        }
        if let Ok(removed) = removed.as_ref().map(String::as_str)
            && !removed.is_empty()
        {
            sections.push(format!(
                "Commits the branch had when the round started and no longer has:\n\n```\n{removed}\n```"
            ));
        }
    }
    if !changes.is_empty() {
        sections.push(format!(
            "Changes in the worktree:\n\n```\n{}\n```",
            changes.trim_end_matches(eo_js::is_js_whitespace)
        ));
    }
    let what = match (moved, changes.is_empty()) {
        (true, false) => format!("moved {key}'s branch and left changes in its worktree"),
        (true, true) => format!("moved {key}'s branch"),
        _ => format!("left changes in {key}'s worktree"),
    };
    let back = if moved {
        format!(" — the branch on {was}")
    } else {
        String::new()
    };
    Ok(with_comment(
        check(
            "untouched-tree",
            false,
            Some(true),
            format!("This planning run was to change nothing, and it {what}, so it failed."),
        ),
        format!(
            "This run was asked to plan a response to the pull request comments and change nothing, and it {what}. So the run failed, and its plan was not posted.\n\n{}\n\nNothing has been discarded or reverted. Whoever plans again must put the worktree and the branch back as they were first{back}: a plan proposes, and changes are made only once a person approves it.",
            sections.join("\n\n")
        ),
    ))
}

/// `rawOf(run)`: what a builtin's run recorded as its outcome, where it is an object.
fn raw_of(run: &Value) -> Option<&Map<String, Value>> {
    run["result"]["raw"].as_object()
}

/// `commentsAwaitingPlan(db, itemId)`'s ids: what the watch's newest answer handed to planning.
pub fn comments_awaiting_plan(store: &Store, item_id: &str) -> Result<Vec<String>, String> {
    let runs = eo_core::core::store::runs::list_runs_for_item(store, item_id).map_err(thrown)?;
    let latest = runs.iter().rev().find(|run| {
        run["action"] == WATCH_PULL_REQUEST_ACTION
            && run["status"] == "succeeded"
            && answer_of(run).is_some_and(|answer| answer != "waiting")
    });
    let Some(latest) = latest
        .filter(|run| answer_of(run).is_some_and(|answer| PLANNING_ANSWERS.contains(&answer)))
    else {
        return Ok(Vec::new());
    };
    let Some(Value::Array(handled)) = raw_of(latest).and_then(|raw| raw.get("handled")) else {
        return Ok(Vec::new());
    };
    let mut ids: Vec<String> = Vec::new();
    for id in handled.iter().filter_map(Value::as_str) {
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

/// `z.string().min(1)`: a string of at least one UTF-16 unit.
fn filled(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| !text.is_empty())
}

/// `PlanCommentResponseOutputSchema.safeParse(result)`: each planned comment's id, where the answer
/// is a plan.
fn planned_comment_ids(result: &Value) -> Option<Vec<String>> {
    let fields = result.as_object()?;
    if !filled(fields.get("summary")) {
        return None;
    }
    match fields.get("memoryUsed") {
        None => {}
        Some(Value::Array(ids)) if ids.iter().all(Value::is_string) => {}
        Some(_) => return None,
    }
    let comments = fields.get("comments")?.as_array()?;
    let mut ids = Vec::new();
    for comment in comments {
        let comment = comment.as_object()?;
        let change_ok = match comment.get("change") {
            Some(Value::Null) => true,
            change => filled(change),
        };
        if !filled(comment.get("comment_id")) || !change_ok || !filled(comment.get("reply")) {
            return None;
        }
        ids.push(comment["comment_id"].as_str()?.to_owned());
    }
    Some(ids)
}

/// `planCoverageCheck(db, item, result)`: the plan answers once for every comment awaiting one, and
/// for no other (EO-760).
fn plan_coverage_check(
    store: &Store,
    item: &Value,
    result: &Value,
) -> Result<Map<String, Value>, String> {
    let awaiting = comments_awaiting_plan(store, item["id"].as_str().unwrap_or_default())?;
    let parsed = planned_comment_ids(result);
    let named = parsed.clone().unwrap_or_default();
    let missing: Vec<&String> = awaiting.iter().filter(|id| !named.contains(id)).collect();
    let mut unknown: Vec<&String> = Vec::new();
    for id in named.iter().filter(|id| !awaiting.contains(id)) {
        if !unknown.contains(&id) {
            unknown.push(id);
        }
    }
    let mut twice: Vec<&String> = Vec::new();
    for (index, id) in named.iter().enumerate() {
        let first = named.iter().position(|other| other == id);
        if first != Some(index) && awaiting.contains(id) && !twice.contains(&id) {
            twice.push(id);
        }
    }
    if parsed.is_some() && missing.is_empty() && unknown.is_empty() && twice.is_empty() {
        let plural = if awaiting.len() == 1 { "" } else { "s" };
        return Ok(check(
            "plan-coverage",
            true,
            Some(true),
            format!(
                "The plan answers for each of the {} comment{plural} awaiting a plan, and for nothing else.",
                awaiting.len()
            ),
        ));
    }
    let list = |ids: &[&String]| {
        ids.iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut problems: Vec<String> = Vec::new();
    if parsed.is_none() {
        problems.push("The answer could not be read as a plan.".into());
    }
    let some = |count: usize| if count == 1 { "a comment" } else { "comments" };
    if !missing.is_empty() {
        problems.push(format!(
            "It leaves out {} awaiting a plan: {}.",
            some(missing.len()),
            list(&missing)
        ));
    }
    if !unknown.is_empty() {
        problems.push(format!(
            "It names {} not awaiting a plan: {}.",
            some(unknown.len()),
            list(&unknown)
        ));
    }
    if !twice.is_empty() {
        problems.push(format!(
            "It plans for {} more than once: {}.",
            some(twice.len()),
            list(&twice)
        ));
    }
    let awaiting_refs: Vec<&String> = awaiting.iter().collect();
    let tail = if awaiting.is_empty() {
        "No comment is awaiting a plan.".to_owned()
    } else {
        format!("The comments awaiting a plan: {}.", list(&awaiting_refs))
    };
    Ok(with_comment(
        check(
            "plan-coverage",
            false,
            Some(true),
            "The plan does not answer for exactly the comments awaiting one, so it was refused."
                .into(),
        ),
        format!(
            "The plan was refused: it must answer once for every comment awaiting a plan, and for no other. {}\n\n{tail}",
            problems.join(" ")
        ),
    ))
}

/// `recordBranchHead(db, item, runId)` (EO-930): which commit the item's branch is on, appended to
/// the run where both can be read.
pub async fn record_branch_head(store: &Store, item: &Value, run_id: &str) -> Result<(), String> {
    let stored = get_item(store, item["id"].as_str().unwrap_or_default())
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let workspace = match stored["workspaceId"].as_str() {
        Some(id) => get_git_workspace(store, id).map_err(thrown)?,
        None => None,
    };
    let Some(workspace) = workspace else {
        return Ok(());
    };
    let branch = item_branch_name(store, &stored).await.map_err(thrown)?;
    let head = git::run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
        &config_text(&workspace, "repoPath"),
    )
    .await;
    let Ok(commit) = head else {
        return Ok(());
    };
    if commit.is_empty()
        || eo_core::core::store::runs::get_run(store, run_id)
            .map_err(thrown)?
            .is_none()
    {
        return Ok(());
    }
    eo_core::core::store::run_events::append_run_event(
        store,
        run_id,
        &json!(BRANCH_HEAD_EVENT),
        &json!({ "commit": commit, "branch": branch }),
    )
    .map_err(thrown)
}

/// `namesKey(message, key)`: the key whole, in any case — `EO-12` is not in `EO-123` (EO-768).
pub fn names_key(message: &str, key: &str) -> bool {
    let haystack: Vec<char> = message.chars().collect();
    let needle: Vec<char> = key.chars().collect();
    if needle.is_empty() || needle.len() > haystack.len() {
        return needle.is_empty();
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    (0..=haystack.len() - needle.len()).any(|at| {
        needle.iter().enumerate().all(|(offset, wanted)| {
            haystack
                .get(at + offset)
                .is_some_and(|got| same(*got, *wanted))
        }) && (at == 0
            || haystack
                .get(at - 1)
                .is_none_or(|before| !before.is_ascii_alphanumeric()))
            && haystack
                .get(at + needle.len())
                .is_none_or(|after| !after.is_ascii_digit())
    })
}

/// `commitNamingCheck(db, item, range)` (EO-768): none where no Reference names the work.
pub async fn commit_naming_check(
    store: &Store,
    item: &Value,
    range: Option<&(String, String)>,
) -> Result<Option<Map<String, Value>>, String> {
    let parent = match item["parentId"].as_str() {
        Some(id) => get_item(store, id).map_err(thrown)?,
        None => None,
    };
    let Some((reference, keys)) = crate::sections::commit_naming(item, parent.as_ref()) else {
        return Ok(None);
    };
    let (Some((from, to)), Some(workspace_id)) = (range, item["workspaceId"].as_str()) else {
        return Ok(None);
    };
    let Some(workspace) = get_git_workspace(store, workspace_id).map_err(thrown)? else {
        return Ok(None);
    };
    let repo_path = config_text(&workspace, "repoPath");
    let remote = config_text(&workspace, "forgeRemote");
    let revisions: Vec<String> = match resolve_remote_ref(&repo_path, &remote, to, None).await {
        RemoteRefResolution::Remote {
            reference: remote_ref,
            ..
        } => vec![
            "--cherry-pick".into(),
            "--right-only".into(),
            format!("{remote_ref}...{to}"),
            format!("^{from}"),
        ],
        _ => vec![format!("{from}..{to}")],
    };
    let mut args: Vec<&str> = vec!["log", "--format=%h%x1f%s%x1f%B%x1e"];
    args.extend(revisions.iter().map(String::as_str));
    args.push("--");
    let listed = match git::run(&args, &repo_path).await {
        Ok(listed) => listed,
        Err(error) => {
            return Ok(Some(check(
                "commit-naming",
                false,
                Some(true),
                format!("EO could not read the commit messages on {to}: {error}"),
            )));
        }
    };
    let mut offending: Vec<(String, String, Vec<String>)> = Vec::new();
    for record in listed.split('\u{1e}') {
        let record = record.strip_prefix('\n').unwrap_or(record);
        if record.is_empty() {
            continue;
        }
        let mut parts = record.split('\u{1f}');
        let hash = parts.next().unwrap_or_default().to_owned();
        let subject = parts.next().unwrap_or_default().to_owned();
        let body = parts.next().unwrap_or_default();
        let named: Vec<String> = keys
            .iter()
            .filter(|key| names_key(body, key))
            .cloned()
            .collect();
        if !named.is_empty() {
            offending.push((hash, subject, named));
        }
    }
    if offending.is_empty() {
        return Ok(Some(check(
            "commit-naming",
            true,
            Some(true),
            format!(
                "No commit this branch adds names this work's EO or Jira keys; it is filed under {reference}."
            ),
        )));
    }
    let one = offending.len() == 1;
    let count = if one {
        "A commit".to_owned()
    } else {
        format!("{} commits", offending.len())
    };
    let listed = offending
        .iter()
        .map(|(hash, subject, named)| format!("- {hash} {subject} — names {}", named.join(", ")))
        .collect::<Vec<_>>()
        .join("\n");
    let adds = if one {
        "a commit this branch adds names a key".to_owned()
    } else {
        format!("{} commits this branch adds name keys", offending.len())
    };
    Ok(Some(with_comment(
        check(
            "commit-naming",
            false,
            Some(true),
            format!(
                "{count} on this branch name{} a key, where this work is filed under {reference}.",
                if one { "s" } else { "" }
            ),
        ),
        format!(
            "This work is filed under {reference}, and {adds} that should stay out of commit messages:\n{listed}\n\nReword {} so the message{} refer to the work as {reference}, and keep {} and every Jira key out of the subject and the body.",
            if one { "it" } else { "them" },
            if one { "" } else { "s" },
            keys.join(", ")
        ),
    )))
}

/// `artifacts(item, run)` (EO-298): the branch's diff over the range the implementation check
/// measured, for an `implement` run only.
pub async fn artifacts(
    store: &Store,
    worktree_root: Option<&str>,
    item: &Value,
    run: &VerifiableRun<'_>,
) -> Result<Vec<Value>, String> {
    let Some(workspace_id) = run
        .workspace_id
        .filter(|_| run.action == "implement" && run.pack_action)
    else {
        return Ok(Vec::new());
    };
    let workspace = get_git_workspace(store, workspace_id).map_err(thrown)?;
    let range = verified_range(store, worktree_root, item).await?;
    let (Some(workspace), Some((from, to))) = (workspace, range) else {
        return Ok(Vec::new());
    };
    let diff = git::run(
        &["diff", &format!("{from}...{to}")],
        &config_text(&workspace, "repoPath"),
    )
    .await;
    let Some(diff) = diff.ok().filter(|diff| !diff.is_empty()) else {
        return Ok(Vec::new());
    };
    Ok(vec![json!({
        "kind": "diff",
        "name": format!("{}.diff", item["key"].as_str().unwrap_or_default()),
        "mediaType": "text/x-diff",
        "body": diff,
    })])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_named_only_whole() {
        assert!(names_key("Fix EO-12: tidy", "EO-12"));
        assert!(names_key("fix eo-12", "EO-12"));
        assert!(!names_key("Fix EO-123", "EO-12"));
        assert!(!names_key("XEO-12", "EO-12"));
        assert!(names_key("(EO-12a)", "EO-12"));
    }

    #[test]
    fn a_plan_is_read_as_the_schema_reads_it() {
        let plan = json!({ "summary": "s", "comments": [{ "comment_id": "c1", "change": null, "reply": "r" }] });
        assert_eq!(planned_comment_ids(&plan), Some(vec!["c1".to_owned()]));
        let missing_change =
            json!({ "summary": "s", "comments": [{ "comment_id": "c1", "reply": "r" }] });
        assert_eq!(planned_comment_ids(&missing_change), None);
        assert_eq!(
            planned_comment_ids(&json!({ "summary": "", "comments": [] })),
            None
        );
    }

    #[test]
    fn a_borrowed_file_is_said_with_where_it_came_from() {
        let one = borrowed_files_check(&[BorrowedFile {
            path: "a.ts".into(),
            from_item_key: "SC-2".into(),
        }]);
        assert_eq!(
            one["describes"],
            "A file on this branch is byte-identical to SC-2's unmerged work."
        );
        assert_eq!(borrowed_files_check(&[])["passed"], true);
    }
}
