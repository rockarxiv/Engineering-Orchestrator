//! `workspace/worktrees.ts`: EO's git plumbing for an item's checkout (G-01): where it goes, how
//! it is cut, re-attached or reused, what may stop its removal, and which checkouts are EO's.
//! It takes no database: everything about an item arrives as a key, a branch and a config.

use std::future::Future;
use std::pin::Pin;

use eo_core::core::supervisor::side_call_slots::AbortSignal;

use super::branch_prefix::DEFAULT_BRANCH_PREFIX;
use super::excludes::exclude_generated_directories;
use super::git::{self, code_span};
use super::remote_ref::{RemoteRefResolution, resolve_remote_ref};
use super::work_name::{WorkName, WorkNameKind};

/// `WORKTREE_AGENT_DIRECTORY` (`agentAttachments/worktreeSkills.ts`).
pub const WORKTREE_AGENT_DIRECTORY: &str = ".agent";
/// `WORKTREE_SKILLS_SUBDIRECTORY`.
const WORKTREE_SKILLS_SUBDIRECTORY: &str = "skills";
/// `WORKTREE_SKILLS_PATH`.
const WORKTREE_SKILLS_PATH: &str = ".agent/skills";
/// `OWNERSHIP_MARKER`, its sentinel and how large it may be.
const OWNERSHIP_MARKER: &str = ".eo-delivered";
const OWNERSHIP_SENTINEL: &str = "EO-DELIVERED-SKILL-FOLDER v1\n";
const OWNERSHIP_MARKER_MAX_BYTES: u64 = 4096;
/// `REPOSITORY_INDEX_DIRECTORIES` (`repositoryIntelligence/composition.ts`).
pub const REPOSITORY_INDEX_DIRECTORIES: [&str; 1] = [".codewiki"];
/// `TICKET_FILES_DIRECTORY` (`ticketFiles.ts`).
pub const TICKET_FILES_DIRECTORY: &str = ".eo-attachments";

/// `WorktreeRunOptions`: cancellation and narration.
#[derive(Default, Clone, Copy)]
pub struct RunOptions<'a> {
    pub signal: Option<&'a AbortSignal>,
    pub progress: Option<&'a dyn Fn(&str)>,
}

impl RunOptions<'_> {
    fn say(&self, text: &str) {
        if let Some(progress) = self.progress {
            progress(text);
        }
    }

    fn aborted(&self) -> bool {
        self.signal.is_some_and(AbortSignal::aborted)
    }

    fn git(&self) -> git::GitOptions {
        git::GitOptions::cancelled_by(self.signal)
    }
}

/// A refusal: the sentence, and the answers it offers where it offers any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: String,
    pub options: Option<Vec<String>>,
}

impl Refusal {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            options: None,
        }
    }
}

/// `WorktreeResult<T>`.
pub type WorktreeResult<T> = Result<T, Refusal>;

/// `StartPointResolver`.
pub type StartPointResolver<'a> =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = WorktreeResult<String>> + 'a>> + 'a>;

/// `WorktreeConfig`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeConfig {
    pub repo_path: String,
    pub base_branch: String,
    pub worktree_root: Option<String>,
}

impl WorktreeConfig {
    fn root(&self) -> String {
        self.worktree_root
            .clone()
            .unwrap_or_else(default_worktree_root)
    }
}

/// `CreatedWorktree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedWorktree {
    pub item_key: String,
    pub path: String,
    pub branch: String,
}

/// `BranchNaming`.
#[derive(Debug, Clone, Default)]
pub struct BranchNaming {
    pub branch: Option<String>,
    pub name: Option<WorkName>,
    pub prefix: Option<String>,
    /// The remote a branch a person named is looked for on.
    pub named_remote: Option<String>,
}

/// `cancelled(what)`.
fn cancelled<T>(what: &str) -> WorktreeResult<T> {
    Err(Refusal::new(format!("{what} was cancelled.")))
}

/// `defaultWorktreeRoot()`: `~/.eo/worktrees`.
pub fn default_worktree_root() -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    git::join(&[&home, ".eo", "worktrees"])
}

/// `branchNameFor(itemKey, name, prefix)`.
pub fn branch_name_for(item_key: &str, name: Option<&WorkName>, prefix: &str) -> String {
    match name {
        Some(WorkName {
            kind: WorkNameKind::Reference,
            value,
        }) => format!("{prefix}/{value}-{item_key}"),
        Some(WorkName {
            kind: WorkNameKind::Jira,
            value,
        }) => format!("{prefix}/{value}"),
        _ => format!("{prefix}/{item_key}"),
    }
}

/// `worktreePathFor(itemKey, root)`.
pub fn worktree_path_for(item_key: &str, root: &str) -> String {
    git::join(&[root, item_key])
}

/// `resolveBranch(itemKey, naming)`.
fn resolve_branch(item_key: &str, naming: &BranchNaming) -> String {
    naming.branch.clone().unwrap_or_else(|| {
        branch_name_for(
            item_key,
            naming.name.as_ref(),
            naming.prefix.as_deref().unwrap_or(DEFAULT_BRANCH_PREFIX),
        )
    })
}

/// `EO_GENERATED_DIRECTORIES`.
const EO_GENERATED_DIRECTORIES: [&str; 3] = [
    WORKTREE_AGENT_DIRECTORY,
    REPOSITORY_INDEX_DIRECTORIES[0],
    TICKET_FILES_DIRECTORY,
];

/// `excludeEoDirectories(path, options)`: never fails a dispatch, says what it did.
pub async fn exclude_eo_directories(path: &str, options: RunOptions<'_>) {
    match exclude_generated_directories(path, &EO_GENERATED_DIRECTORIES).await {
        Err(reason) => options.say(&format!(
            "Could not keep EO's own directories out of git status for {path}: {reason}"
        )),
        Ok((added, file)) => {
            if !added.is_empty() {
                options.say(&format!(
                    "Excluded {} — EO's own — through {file}, which is untracked and in nobody's diff.",
                    added.join(", ")
                ));
            }
        }
    }
}

/// `createWorktree(config, itemKey, startPoint, naming)`.
pub async fn create_worktree(
    config: &WorktreeConfig,
    item_key: &str,
    start_point: Option<&str>,
    naming: &BranchNaming,
    options: RunOptions<'_>,
) -> WorktreeResult<CreatedWorktree> {
    let repo_path = &config.repo_path;
    if options.aborted() {
        return cancelled(&format!("Cutting a worktree for {item_key}"));
    }
    if !git::is_git_repo(repo_path).await {
        return Err(Refusal::new(format!(
            "The configured repo path is not a git repository: {}",
            code_span(repo_path)
        )));
    }
    let branch = resolve_branch(item_key, naming);
    if git::branch_exists(repo_path, &branch).await {
        return Err(Refusal::new(format!(
            "The branch \"{branch}\" already exists. It may hold earlier work for {item_key}, so nothing was created — delete or rename it, then reply to retry."
        )));
    }
    let start_point = start_point.unwrap_or(&config.base_branch);
    let path = worktree_path_for(item_key, &config.root());
    if let Err(error) = git::git(
        &["worktree", "add", &path, "-b", &branch, start_point],
        repo_path,
        &options.git(),
    )
    .await
    {
        return Err(Refusal::new(format!(
            "Could not create a worktree for {item_key} at {}: {}",
            code_span(&path),
            code_span(&error)
        )));
    }
    options.say(&format!(
        "Cut \"{branch}\" from {start_point}, checked out at {path}."
    ));
    exclude_eo_directories(&path, options).await;
    Ok(CreatedWorktree {
        item_key: item_key.to_owned(),
        path,
        branch,
    })
}

/// `ensureWorktree(config, itemKey, resolveStartPoint, naming)`: the item's checkout, reused,
/// re-attached, checked out from the remote or cut, or why none could be.
pub async fn ensure_worktree<'a>(
    config: &WorktreeConfig,
    item_key: &str,
    resolve_start_point: Option<StartPointResolver<'a>>,
    naming: &BranchNaming,
    options: RunOptions<'_>,
) -> WorktreeResult<CreatedWorktree> {
    let path = worktree_path_for(item_key, &config.root());
    let branch = resolve_branch(item_key, naming);
    let made = || CreatedWorktree {
        item_key: item_key.to_owned(),
        path: path.clone(),
        branch: branch.clone(),
    };
    if options.aborted() {
        return cancelled(&format!("Preparing the worktree for {item_key}"));
    }
    if let Ok(listed) = git::list_worktrees(&config.repo_path).await {
        if listed.iter().any(|entry| {
            git::same_path(&entry.path, &path) && entry.branch.as_deref() == Some(&branch)
        }) {
            options.say(&format!(
                "Reusing the worktree already at {path} on \"{branch}\"."
            ));
            exclude_eo_directories(&path, options).await;
            return Ok(made());
        }
        if let Some(elsewhere) = listed
            .iter()
            .find(|entry| entry.branch.as_deref() == Some(&branch))
        {
            return Err(Refusal::new(if naming.named_remote.is_some() {
                format!(
                    "The branch \"{branch}\" named for {item_key} is already checked out in another working copy, at {}, and git will not check out one branch in two places. EO left that checkout exactly as it is and created nothing. Switch it to another branch (or remove that worktree), then reply to retry.",
                    code_span(&elsewhere.path)
                )
            } else {
                format!(
                    "The branch \"{branch}\" is already checked out at {}, which is not where EO expects it ({}). Remove that worktree or move it back, then reply to retry.",
                    code_span(&elsewhere.path),
                    code_span(&path)
                )
            }));
        }
    }

    match inspect_worktree_path(&config.repo_path, &path, &branch).await {
        Occupancy::Ours => {
            options.say(&format!(
                "Found \"{branch}\" already checked out at {path}, so it is being used as it stands rather than re-created."
            ));
            exclude_eo_directories(&path, options).await;
            return Ok(made());
        }
        Occupancy::OtherBranch(other) => {
            return Err(Refusal::new(format!(
                "{item_key}'s worktree goes at {}, and that path already holds a checkout of \"{other}\" rather than \"{branch}\". Move or remove that checkout, then reply to retry.",
                code_span(&path)
            )));
        }
        Occupancy::Occupied(found) => {
            return Err(Refusal::new(format!(
                "{item_key}'s worktree goes at {}, and that path already holds {found}. Nothing was created or re-attached there — clear the path or move what is in it, then reply to retry.",
                code_span(&path)
            )));
        }
        Occupancy::Unknown(error) => {
            return Err(Refusal::new(format!(
                "Could not read what is at {}, where {item_key}'s worktree goes, so nothing was created or re-attached there: {error}. Deal with the path, then reply to retry.",
                code_span(&path)
            )));
        }
        Occupancy::Vacant => {}
    }

    if git::branch_exists(&config.repo_path, &branch).await {
        options.say(&format!(
            "\"{branch}\" already exists, so its checkout is being put back at {path} rather than started over."
        ));
        return reattach_worktree(config, item_key, &path, &branch, options).await;
    }
    if let Some(remote) = &naming.named_remote {
        return attach_remote_branch(config, item_key, &path, &branch, remote, options).await;
    }
    let Some(resolve_start_point) = resolve_start_point else {
        return create_worktree(config, item_key, None, naming, options).await;
    };
    options.say(&format!("Working out where to cut \"{branch}\" from."));
    let start_point = resolve_start_point().await;
    if options.aborted() {
        return cancelled(&format!("Cutting a worktree for {item_key}"));
    }
    let start_point = start_point?;
    create_worktree(config, item_key, Some(&start_point), naming, options).await
}

/// `reattachWorktree`: a branch that exists, checked out again where it belongs.
async fn reattach_worktree(
    config: &WorktreeConfig,
    item_key: &str,
    path: &str,
    branch: &str,
    options: RunOptions<'_>,
) -> WorktreeResult<CreatedWorktree> {
    if let Err(error) = git::git(
        &["worktree", "add", path, branch],
        &config.repo_path,
        &options.git(),
    )
    .await
    {
        return Err(Refusal::new(format!(
            "Could not re-attach the worktree for {item_key} at {} on its existing branch \"{branch}\": {}",
            code_span(path),
            code_span(&error)
        )));
    }
    options.say(&format!(
        "Checked \"{branch}\" back out at {path}, keeping every commit already on it."
    ));
    exclude_eo_directories(path, options).await;
    Ok(CreatedWorktree {
        item_key: item_key.to_owned(),
        path: path.to_owned(),
        branch: branch.to_owned(),
    })
}

/// `attachRemoteBranch`: a branch a person named, checked out from the remote, never created.
async fn attach_remote_branch(
    config: &WorktreeConfig,
    item_key: &str,
    path: &str,
    branch: &str,
    remote: &str,
    options: RunOptions<'_>,
) -> WorktreeResult<CreatedWorktree> {
    options.say(&format!(
        "\"{branch}\" is not in this repository, so EO is looking for it on {remote}."
    ));
    let resolved = resolve_remote_ref(&config.repo_path, remote, branch, options.signal).await;
    if options.aborted() {
        return cancelled(&format!("Checking out \"{branch}\" for {item_key}"));
    }
    let nothing = format!(
        "Nothing was created. Push it to `{remote}`, or change or clear the branch named on {item_key}, then reply to retry."
    );
    let reference = match resolved {
        RemoteRefResolution::NoRemote => {
            return Err(Refusal::new(format!(
                "The branch \"{branch}\" named for {item_key} does not exist in this repository, and the repository has no remote called `{remote}` to look for it on. {nothing}"
            )));
        }
        RemoteRefResolution::Unresolved(problem) => {
            return Err(Refusal::new(format!(
                "The branch \"{branch}\" named for {item_key} exists neither in this repository nor on `{remote}`: {problem} {nothing}"
            )));
        }
        RemoteRefResolution::Remote {
            unconfirmed: Some(unconfirmed),
            ..
        } => {
            return Err(Refusal::new(format!(
                "The branch \"{branch}\" named for {item_key} is not in this repository, and EO could not confirm it is still on `{remote}`: `git fetch {remote} {branch}` failed: {unconfirmed} {nothing}"
            )));
        }
        RemoteRefResolution::Remote { reference, .. } => reference,
    };
    if let Err(error) = git::git(
        &[
            "worktree",
            "add",
            "--no-track",
            "-b",
            branch,
            path,
            &reference,
        ],
        &config.repo_path,
        &options.git(),
    )
    .await
    {
        return Err(Refusal::new(format!(
            "Could not check out \"{branch}\" from {remote} for {item_key} at {}: {}",
            code_span(path),
            code_span(&error)
        )));
    }
    let _ = git::run(
        &["branch", &format!("--set-upstream-to={reference}"), branch],
        &config.repo_path,
    )
    .await;
    options.say(&format!(
        "Checked out \"{branch}\" from {remote} at {path}, keeping every commit already on it."
    ));
    exclude_eo_directories(path, options).await;
    Ok(CreatedWorktree {
        item_key: item_key.to_owned(),
        path: path.to_owned(),
        branch: branch.to_owned(),
    })
}

/// `PathOccupancy`.
enum Occupancy {
    Vacant,
    Ours,
    OtherBranch(String),
    Occupied(String),
    Unknown(String),
}

/// `describeError(failure)`: an `fs` failure as a code span of Node's message.
fn describe_error(error: &std::io::Error, syscall: &str, path: &str) -> String {
    code_span(&git::node_fs_message(error, syscall, path))
}

/// `inspectWorktreePath(repoPath, path, branch)`.
async fn inspect_worktree_path(repo_path: &str, path: &str, branch: &str) -> Occupancy {
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Occupancy::Vacant,
        Err(error) => return Occupancy::Unknown(describe_error(&error, "lstat", path)),
    };
    if !found.is_dir() {
        return Occupancy::Occupied(
            if found.file_type().is_symlink() {
                "a symbolic link, not a directory"
            } else {
                "a file, not a directory"
            }
            .to_owned(),
        );
    }
    let mut entries: Vec<String> = match std::fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Occupancy::Vacant,
        Err(error) => return Occupancy::Unknown(describe_error(&error, "scandir", path)),
    };
    // `readdir(path).sort()`: JavaScript's default order, by UTF-16 code unit, so the refusal
    // names the same entries whatever order the file system lists them in.
    entries.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    if entries.is_empty() {
        return Occupancy::Vacant;
    }
    match git::run(&["rev-parse", "--show-toplevel"], path).await {
        Ok(toplevel) if !toplevel.is_empty() && git::same_path(&toplevel, path) => {}
        _ => return Occupancy::Occupied(describe_contents(&entries)),
    }
    let (Some(theirs), Some(ours)) = (common_git_dir(path).await, common_git_dir(repo_path).await)
    else {
        return Occupancy::Unknown(format!(
            "could not work out which repository the checkout at {} belongs to",
            code_span(path)
        ));
    };
    if !git::same_path(&theirs, &ours) {
        return Occupancy::Occupied(format!(
            "a checkout of a different repository ({})",
            code_span(&theirs)
        ));
    }
    let head = match git::current_branch(path).await {
        Ok(head) => head,
        Err(error) => return Occupancy::Unknown(code_span(&error)),
    };
    if head == "HEAD" {
        let commit = git::run(&["rev-parse", "--short", "HEAD"], path).await;
        return Occupancy::Occupied(format!(
            "a checkout with a detached HEAD{}, not on any branch",
            commit
                .map(|commit| format!(" at {commit}"))
                .unwrap_or_default()
        ));
    }
    if head != branch {
        return Occupancy::OtherBranch(head);
    }
    Occupancy::Ours
}

/// `commonGitDir(cwd)`.
async fn common_git_dir(cwd: &str) -> Option<String> {
    let found = git::run(&["rev-parse", "--git-common-dir"], cwd)
        .await
        .ok()?;
    if found.is_empty() {
        return None;
    }
    Some(if git::is_absolute(&found) {
        found
    } else {
        git::join(&[cwd, &found])
    })
}

/// `describeContents(entries)`.
fn describe_contents(entries: &[String]) -> String {
    let shown: Vec<&str> = entries.iter().take(3).map(String::as_str).collect();
    let rest = entries.len() - shown.len();
    format!(
        "a directory that is not a git checkout ({}{})",
        shown.join(", "),
        if rest > 0 {
            format!(" and {rest} more")
        } else {
            String::new()
        }
    )
}

/// `RemoveWorktreeOptions`.
#[derive(Debug, Clone, Default)]
pub struct RemoveOptions {
    pub force: bool,
    pub delete_branch: bool,
    pub branch: Option<String>,
    pub named_branch: bool,
}

/// `RemovalRefusal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalRefusal {
    UncommittedChanges,
    RemovalFailed,
}

/// `RemoveWorktreeResult`'s refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalRefused {
    pub reason: String,
    pub refusal: RemovalRefusal,
}

fn refused(refusal: RemovalRefusal, reason: String) -> Result<(), RemovalRefused> {
    Err(RemovalRefused { reason, refusal })
}

/// `windowsLongPathRemediation(evidence, platform)`.
fn windows_long_path_remediation(evidence: &str) -> String {
    let lowered = evidence.to_lowercase();
    let path_length = lowered.contains("file name too long")
        || lowered.contains("filename too long")
        || lowered.contains("enametoolong");
    if !cfg!(windows) || !path_length {
        return String::new();
    }
    "\n\nThis is Windows' 260-character path limit, and EO already passes core.longpaths to git, so the remaining fix is at the OS level: enable Windows long-path support — Group Policy \"Enable Win32 long paths\", or set HKLM\\SYSTEM\\CurrentControlSet\\Control\\FileSystem\\LongPathsEnabled to 1 — then reboot and release the worktree again.".to_owned()
}

/// `checkPath(path)`.
enum PathCheck {
    Gone,
    Present,
    Unknown(String),
}

fn check_path(path: &str) -> PathCheck {
    match std::fs::symlink_metadata(path) {
        Ok(_) => PathCheck::Present,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => PathCheck::Gone,
        Err(error) => PathCheck::Unknown(describe_error(&error, "lstat", path)),
    }
}

/// `isDeletedPath(reported, deleted)`.
fn is_deleted_path(reported: &str, deleted: &str) -> bool {
    let parent = git::canonical_path(&git::dirname(deleted));
    git::same_path(reported, &git::join(&[&parent, &git::basename(deleted)]))
}

/// `checkRegistration(repoPath, path)`.
async fn check_registration(repo_path: &str, path: &str) -> PathCheck {
    match git::list_worktrees(repo_path).await {
        Err(error) => PathCheck::Unknown(code_span(&error)),
        Ok(listed) => {
            if listed
                .iter()
                .any(|entry| is_deleted_path(&entry.path, path))
            {
                PathCheck::Present
            } else {
                PathCheck::Gone
            }
        }
    }
}

/// `withDeleteError(deleteError, detail)`.
fn with_delete_error(delete_error: &str, detail: &str) -> String {
    if delete_error.is_empty() {
        detail.to_owned()
    } else {
        format!("{delete_error} — and {detail}")
    }
}

/// `rm(path, { recursive: true, force: true })`.
fn remove_all(path: &str) -> Result<(), std::io::Error> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(found) if found.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
    }
}

/// `clearWorktreeDirectory(repoPath, path)`.
async fn clear_worktree_directory(repo_path: &str, path: &str) -> Result<(), String> {
    let error = remove_all(path)
        .err()
        .map(|error| describe_error(&error, "rm", path))
        .unwrap_or_default();
    let checked = check_path(path);
    if matches!(checked, PathCheck::Gone) {
        let _ = git::run(&["worktree", "unlock", path], repo_path).await;
    }
    let pruned = git::run(&["worktree", "prune"], repo_path).await;
    match checked {
        PathCheck::Present => {
            return Err(if error.is_empty() {
                format!("{} is still on disk.", code_span(path))
            } else {
                error
            });
        }
        PathCheck::Unknown(unknown) => {
            return Err(with_delete_error(
                &error,
                &format!(
                    "whether {} is gone could not be established: {unknown}",
                    code_span(path)
                ),
            ));
        }
        PathCheck::Gone => {}
    }
    let prune = match &pruned {
        Ok(_) => String::new(),
        Err(failed) => format!(" The prune before it failed: {}", code_span(failed)),
    };
    match check_registration(repo_path, path).await {
        PathCheck::Present => Err(with_delete_error(
            &error,
            &format!(
                "the directory is gone, but git still lists it as a worktree of {}, which would make the next dispatch for this ticket reuse a checkout that is not there.{prune}",
                code_span(repo_path)
            ),
        )),
        PathCheck::Unknown(unknown) => Err(with_delete_error(
            &error,
            &format!(
                "the directory is gone, but whether git still lists it as a worktree of {} could not be established: {unknown}.{prune}",
                code_span(repo_path)
            ),
        )),
        PathCheck::Gone => Ok(()),
    }
}

/// `mayClearByHand(path, force)`.
async fn may_clear_by_hand(path: &str, force: bool) -> bool {
    force
        || git::status_porcelain(path)
            .await
            .is_ok_and(|out| out.is_empty())
}

/// `removeWorktree(config, itemKey, options)`: the checkout removed, never its work unless forced.
pub async fn remove_worktree(
    config: &WorktreeConfig,
    item_key: &str,
    options: &RemoveOptions,
) -> Result<(), RemovalRefused> {
    let path = worktree_path_for(item_key, &config.root());
    let branch = options
        .branch
        .clone()
        .unwrap_or_else(|| branch_name_for(item_key, None, DEFAULT_BRANCH_PREFIX));

    if !options.force {
        if let Ok(status) = git::status_porcelain(&path).await {
            let uncommitted = without_repository_index(&status);
            if !uncommitted.is_empty() {
                return refused(
                    RemovalRefusal::UncommittedChanges,
                    format!(
                        "The worktree for {item_key} has uncommitted changes, so it was left alone. Removing it would discard an agent's work — pass force to remove it anyway.\n\n{uncommitted}"
                    ),
                );
            }
        }
        let found = unmanaged_agent_entries(&path);
        let lost = if found.is_empty() {
            Some(Vec::new())
        } else {
            agent_paths_git_would_not_restore(&path).await
        };
        let unmanaged: Vec<String> = match lost {
            None => found,
            Some(lost) => found
                .into_iter()
                .filter(|entry| would_be_lost(entry, &lost))
                .collect(),
        };
        if !unmanaged.is_empty() {
            return refused(
                RemovalRefusal::UncommittedChanges,
                format!(
                    "The worktree for {item_key} holds files under {WORKTREE_AGENT_DIRECTORY}/ that EO did not write, so it was left alone. They are excluded from git — EO excluded them — so removing the worktree would delete them without git ever having said they were there. Move them, or pass force to remove the worktree anyway.\n\n{}",
                    unmanaged.join("\n")
                ),
            );
        }
    }

    let stubborn = discard_repository_indexes(&path);
    let mut args = vec!["worktree", "remove", path.as_str()];
    if options.force {
        args.push("--force");
    }
    match git::run(&args, &config.repo_path).await {
        Ok(_) => match check_path(&path) {
            PathCheck::Gone => {}
            checked => {
                let detail = match &checked {
                    PathCheck::Unknown(error) => format!(
                        "whether {} is gone could not be established: {error}",
                        code_span(&path)
                    ),
                    _ => format!("{} is still on disk", code_span(&path)),
                };
                let evidence = match &checked {
                    PathCheck::Unknown(error) => error.clone(),
                    _ => String::new(),
                };
                return refused(
                    RemovalRefusal::RemovalFailed,
                    format!(
                        "Could not remove the worktree for {item_key}: git worktree remove reported success, but {detail}.{}",
                        windows_long_path_remediation(&evidence)
                    ),
                );
            }
        },
        Err(git_error) => {
            if !may_clear_by_hand(&path, options.force).await {
                let blocked: String = stubborn
                    .iter()
                    .map(|(index, error)| {
                        format!(
                            " EO could not delete the index it generated at {}: {}",
                            code_span(index),
                            code_span(error)
                        )
                    })
                    .collect();
                return refused(
                    RemovalRefusal::RemovalFailed,
                    format!(
                        "Could not remove the worktree for {item_key} at {}: {}{blocked}",
                        code_span(&path),
                        code_span(&git_error)
                    ),
                );
            }
            if let Err(fs_error) = clear_worktree_directory(&config.repo_path, &path).await {
                return refused(
                    RemovalRefusal::RemovalFailed,
                    format!(
                        "Could not remove the worktree for {item_key} at {}. git worktree remove failed: {} — and clearing it directly did not finish either: {fs_error}{}",
                        code_span(&path),
                        code_span(&git_error),
                        windows_long_path_remediation(&format!("{git_error}\n{fs_error}"))
                    ),
                );
            }
        }
    }

    if options.delete_branch
        && !options.named_branch
        && let Err(error) = git::run(&["branch", "-D", &branch], &config.repo_path).await
    {
        return refused(
            RemovalRefusal::RemovalFailed,
            format!(
                "Removed the worktree for {item_key}, but could not delete branch \"{branch}\": {}",
                code_span(&error)
            ),
        );
    }
    Ok(())
}

/// `agentPathsGitWouldNotRestore(worktreePath)`: what under `.agent/` git does not track.
async fn agent_paths_git_would_not_restore(worktree_path: &str) -> Option<Vec<String>> {
    let listed = git::run(
        &[
            "status",
            "--porcelain",
            "-uall",
            "--ignored=matching",
            "--",
            WORKTREE_AGENT_DIRECTORY,
        ],
        worktree_path,
    )
    .await
    .ok()?;
    Some(
        listed
            .split('\n')
            .map(|line| eo_core::ported::js_trim(&utf16_slice_from(line, 3)).to_owned())
            .filter(|path| !path.is_empty())
            .collect(),
    )
}

/// `text.slice(from)` in UTF-16 code units.
fn utf16_slice_from(text: &str, from: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16_lossy(units.get(from..).unwrap_or_default())
}

/// `wouldBeLost(entry, lost)`.
fn would_be_lost(entry: &str, lost: &[String]) -> bool {
    lost.iter().any(|path| {
        let directory = if path.ends_with('/') {
            path.clone()
        } else {
            format!("{path}/")
        };
        path == entry || path.starts_with(&format!("{entry}/")) || entry.starts_with(&directory)
    })
}

/// `eoOwnsSkillDirectory(directory)`.
fn eo_owns_skill_directory(directory: &str) -> bool {
    let marker = git::join(&[directory, OWNERSHIP_MARKER]);
    let Ok(found) = std::fs::symlink_metadata(&marker) else {
        return false;
    };
    if !found.is_file() || found.len() > OWNERSHIP_MARKER_MAX_BYTES {
        return false;
    }
    std::fs::read(&marker)
        .map(|bytes| String::from_utf8_lossy(&bytes).starts_with(OWNERSHIP_SENTINEL))
        .unwrap_or(false)
}

/// `unmanagedAgentEntries(worktreePath)` (`agentAttachments/worktreeSkills.ts`): what under
/// `.agent/` EO did not deliver, sorted.
pub fn unmanaged_agent_entries(worktree_path: &str) -> Vec<String> {
    let root = git::join(&[worktree_path, WORKTREE_AGENT_DIRECTORY]);
    match std::fs::symlink_metadata(&root) {
        Err(_) => {}
        Ok(found) if found.file_type().is_symlink() || !found.is_dir() => {
            return vec![WORKTREE_AGENT_DIRECTORY.to_owned()];
        }
        Ok(_) => {}
    }
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut unmanaged = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !directory || name != WORKTREE_SKILLS_SUBDIRECTORY {
            unmanaged.push(format!("{WORKTREE_AGENT_DIRECTORY}/{name}"));
            continue;
        }
        let skills = git::join(&[&root, &name]);
        let inside = match std::fs::read_dir(&skills) {
            Ok(inside) => inside,
            Err(error) => {
                unmanaged.push(format!(
                    "{WORKTREE_SKILLS_PATH} (could not be read: {})",
                    git::node_fs_message(&error, "scandir", &skills)
                ));
                continue;
            }
        };
        for skill in inside.filter_map(Result::ok) {
            let skill_name = skill.file_name().to_string_lossy().into_owned();
            let owned = skill.file_type().is_ok_and(|kind| kind.is_dir())
                && eo_owns_skill_directory(&git::join(&[&skills, &skill_name]));
            if !owned {
                unmanaged.push(format!("{WORKTREE_SKILLS_PATH}/{skill_name}"));
            }
        }
    }
    unmanaged.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    unmanaged
}

/// `isRepositoryIndexPath(path)` (`repositoryIntelligence/indexPaths.ts`).
pub fn is_repository_index_path(path: &str) -> bool {
    let bare = path.strip_prefix('"').unwrap_or(path);
    bare.split('/')
        .any(|segment| REPOSITORY_INDEX_DIRECTORIES.contains(&segment))
}

/// `withoutRepositoryIndex(porcelain)`: the status with the generated index left out.
pub fn without_repository_index(porcelain: &str) -> String {
    porcelain
        .split('\n')
        .filter(|line| {
            if line.is_empty() {
                return false;
            }
            let rest = utf16_slice_from(line, 3);
            let paths: Vec<&str> = match rest.find(" -> ") {
                None => vec![rest.as_str()],
                Some(arrow) => vec![&rest[..arrow], &rest[arrow + 4..]],
            };
            !paths.iter().all(|path| is_repository_index_path(path))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `discardRepositoryIndexes(root)`: what could not be deleted, by path and error.
pub fn discard_repository_indexes(root: &str) -> Vec<(String, String)> {
    let mut stubborn = Vec::new();
    for directory in REPOSITORY_INDEX_DIRECTORIES {
        let path = git::join(&[root, directory]);
        if let Err(error) = remove_all(&path) {
            stubborn.push((path.clone(), git::node_fs_message(&error, "rm", &path)));
        }
    }
    stubborn
}

/// `isEoWorktree(entry, prefix, root)`.
fn is_eo_worktree(entry: &git::WorktreeEntry, prefix: &str, root: &str) -> bool {
    let Some(branch) = &entry.branch else {
        return false;
    };
    branch.starts_with(&format!("{prefix}/")) || git::same_path(&git::dirname(&entry.path), root)
}

/// `StaleWorktree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleWorktree {
    pub item_key: String,
    pub path: String,
    pub branch: String,
}

/// `listStaleWorktrees(config, hasActiveRun, prefix)`.
pub async fn list_stale_worktrees(
    config: &WorktreeConfig,
    has_active_run: &dyn Fn(&str) -> bool,
    prefix: &str,
) -> WorktreeResult<Vec<StaleWorktree>> {
    let listed = git::list_worktrees(&config.repo_path)
        .await
        .map_err(|error| {
            Refusal::new(format!(
                "Could not list worktrees in {}: {}",
                code_span(&config.repo_path),
                code_span(&error)
            ))
        })?;
    let root = config.root();
    Ok(listed
        .iter()
        .filter(|entry| is_eo_worktree(entry, prefix, &root))
        .filter_map(|entry| {
            let item_key = git::basename(&entry.path);
            (!has_active_run(&item_key)).then(|| StaleWorktree {
                item_key,
                path: entry.path.clone(),
                branch: entry.branch.clone().unwrap_or_default(),
            })
        })
        .collect())
}

/// `HeldWorktree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldWorktree {
    pub item_key: String,
    pub path: String,
    pub branch: String,
    pub size_bytes: u64,
    pub uncommitted_changes: usize,
}

/// `listHeldWorktrees(config, prefix)`: every checkout that is EO's, never one that is not.
pub async fn list_held_worktrees(
    config: &WorktreeConfig,
    prefix: &str,
) -> WorktreeResult<Vec<HeldWorktree>> {
    let listed = git::list_worktrees(&config.repo_path)
        .await
        .map_err(|error| {
            Refusal::new(format!(
                "Could not list worktrees in {}: {}",
                code_span(&config.repo_path),
                code_span(&error)
            ))
        })?;
    let root = config.root();
    let mut held = Vec::new();
    for entry in listed
        .iter()
        .filter(|entry| is_eo_worktree(entry, prefix, &root))
    {
        let status = git::status_porcelain(&entry.path).await;
        held.push(HeldWorktree {
            item_key: git::basename(&entry.path),
            path: entry.path.clone(),
            branch: entry.branch.clone().unwrap_or_default(),
            size_bytes: directory_size(&entry.path),
            uncommitted_changes: match status {
                Ok(out) if !out.is_empty() => out.split('\n').count(),
                _ => 0,
            },
        });
    }
    Ok(held)
}

/// `directorySize(path)`: the bytes under a directory, its symbolic links not followed.
fn directory_size(path: &str) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.filter_map(Result::ok) {
        let child = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            total += directory_size(&child.to_string_lossy());
        } else if let Ok(found) = std::fs::symlink_metadata(&child) {
            total += found.len();
        }
    }
    total
}
