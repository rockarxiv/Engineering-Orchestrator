//! `workspace/git.rs` (`packs/developer/workspace/git.ts`): the one place the developer pack in
//! Rust spawns `git` (G-01: every git call shells out to the binary, no libgit2), with the argv,
//! the environment and the working directory the TypeScript's `git()` runs it with, and its
//! failure read as `extractGitError` reads Node's.
//!
//! What the checkouts (rust/W8.md P1a) call, and since P1b the ancestry check and the rebase that
//! verifying and restacking run (`isAncestor`, `rebaseOntoBase`); the push is P2's.

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use eo_core::core::supervisor::side_call_slots::AbortSignal;

/// `GitOutcome`: git's stdout, trimmed unless asked not to be, or what stopped it.
pub type GitOutcome = Result<String, String>;

/// `GitOptions`.
#[derive(Default, Clone)]
pub struct GitOptions {
    /// Merged over the inherited environment.
    pub env: Vec<(String, String)>,
    pub timeout_ms: Option<u64>,
    /// Kills the process when a person cancels the run this is part of.
    pub signal: Option<AbortSignal>,
    /// Hands back stdout exactly as git wrote it.
    pub untrimmed: bool,
}

impl GitOptions {
    /// Only cancellation.
    pub fn cancelled_by(signal: Option<&AbortSignal>) -> Self {
        Self {
            signal: signal.cloned(),
            ..Self::default()
        }
    }

    /// `NetworkGitOptions` as every network command is run: the non-interactive environment and
    /// a timeout, whatever the caller said (F-06).
    pub fn network(signal: Option<&AbortSignal>) -> Self {
        Self {
            env: NON_INTERACTIVE_GIT_ENV
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            timeout_ms: Some(NETWORK_TIMEOUT_MS),
            signal: signal.cloned(),
            untrimmed: false,
        }
    }
}

/// `NETWORK_TIMEOUT_MS`.
pub const NETWORK_TIMEOUT_MS: u64 = 120_000;

/// `NON_INTERACTIVE_GIT_ENV`.
pub const NON_INTERACTIVE_GIT_ENV: [(&str, &str); 4] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "echo"),
    ("SSH_ASKPASS", "echo"),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

thread_local! {
    /// The variables every git this module runs is given beside the process's own, as a test's
    /// `process.env` gives them to the TypeScript's: a seam for the replay, empty in the app. Per
    /// thread, so two replays telling different stories at once each keep their own.
    static ENVIRONMENT: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Sets the variables every later git on this thread is run with (the replay's scratch
/// configuration).
pub fn set_environment(variables: Vec<(String, String)>) {
    ENVIRONMENT.with(|held| *held.borrow_mut() = variables);
}

/// `composeGitArgs(args, platform)`: `core.longpaths` on Windows (issue #131).
pub fn compose_git_args(args: &[&str]) -> Vec<String> {
    let mut composed = Vec::with_capacity(args.len() + 2);
    if eo_process::platform::Platform::current() == eo_process::platform::Platform::Win32 {
        composed.extend(["-c".to_owned(), "core.longpaths=true".to_owned()]);
    }
    composed.extend(args.iter().map(|arg| (*arg).to_owned()));
    composed
}

/// `git(args, cwd, options)`.
pub async fn git(args: &[&str], cwd: &str, options: &GitOptions) -> GitOutcome {
    let argv = compose_git_args(args);
    let mut command = tokio::process::Command::new("git");
    command
        .args(&argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if !cwd.is_empty() {
        command.current_dir(cwd);
    }
    ENVIRONMENT.with(|held| {
        for (name, value) in held.borrow().iter() {
            command.env(name, value);
        }
    });
    for (name, value) in &options.env {
        command.env(name, value);
    }
    eo_process::sys::hide_window(&mut command);
    let failed = || format!("Command failed: git {}\n", argv.join(" "));
    if options.signal.as_ref().is_some_and(AbortSignal::aborted) {
        return Err("The operation was aborted".to_owned());
    }
    let child = match command.spawn() {
        Ok(child) => child,
        // What Node's `spawn` says of a directory or binary that is not there.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("spawn git ENOENT".to_owned());
        }
        Err(error) => return Err(format!("spawn git {error}")),
    };
    let output = child.wait_with_output();
    let aborted = async {
        match &options.signal {
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    let timed_out = async {
        match options.timeout_ms {
            Some(ms) if ms > 0 => tokio::time::sleep(Duration::from_millis(ms)).await,
            _ => std::future::pending().await,
        }
    };
    let output = tokio::select! {
        output = output => output,
        () = aborted => return Err("The operation was aborted".to_owned()),
        () = timed_out => return Err(failed()),
    };
    let output = match output {
        Ok(output) => output,
        Err(error) => return Err(error.to_string()),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = eo_core::ported::js_trim(&stderr);
        return Err(if stderr.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            format!("{}{stderr}", failed())
        } else {
            stderr.to_owned()
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(if options.untrimmed {
        stdout
    } else {
        eo_core::ported::js_trim(&stdout).to_owned()
    })
}

/// `git(args, cwd)` with no options.
pub async fn run(args: &[&str], cwd: &str) -> GitOutcome {
    git(args, cwd, &GitOptions::default()).await
}

/// `isGitRepo(path)`.
pub async fn is_git_repo(path: &str) -> bool {
    run(&["rev-parse", "--is-inside-work-tree"], path)
        .await
        .is_ok_and(|out| out == "true")
}

/// `globalUserEmail()`: `git config --global user.email` from where EO runs, or none.
pub async fn global_user_email() -> Option<String> {
    let cwd = std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let email = run(&["config", "--global", "user.email"], &cwd)
        .await
        .ok()?;
    let email = eo_core::ported::js_trim(&email);
    (!email.is_empty()).then(|| email.to_owned())
}

/// `statusPorcelain(repoPath)`.
pub async fn status_porcelain(repo_path: &str) -> GitOutcome {
    run(&["status", "--porcelain"], repo_path).await
}

/// `currentBranch(repoPath)`.
pub async fn current_branch(repo_path: &str) -> GitOutcome {
    run(&["rev-parse", "--abbrev-ref", "HEAD"], repo_path).await
}

/// `branchExists(repoPath, branch)`: a local branch of this exact name.
pub async fn branch_exists(repo_path: &str, branch: &str) -> bool {
    run(
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
        repo_path,
    )
    .await
    .is_ok()
}

/// `refExists(repoPath, ref)`: anything that resolves to a commit.
pub async fn ref_exists(repo_path: &str, reference: &str) -> bool {
    run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        repo_path,
    )
    .await
    .is_ok_and(|out| !out.is_empty())
}

/// `remoteUrl(repoPath, remote)`.
pub async fn remote_url(repo_path: &str, remote: &str) -> GitOutcome {
    run(&["remote", "get-url", remote], repo_path).await
}

/// `fetchBranch(repoPath, remote, branch)`: the remote-tracking ref it wrote and its commit.
pub async fn fetch_branch(
    repo_path: &str,
    remote: &str,
    branch: &str,
    signal: Option<&AbortSignal>,
) -> Result<(String, String), String> {
    let reference = format!("refs/remotes/{remote}/{branch}");
    git(
        &[
            "fetch",
            remote,
            &format!("+refs/heads/{branch}:{reference}"),
        ],
        repo_path,
        &GitOptions::network(signal),
    )
    .await?;
    let commit = run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        repo_path,
    )
    .await;
    match commit {
        Ok(commit) if !commit.is_empty() => Ok((reference, commit)),
        _ => Err(format!(
            "`git fetch {remote} {branch}` succeeded, but wrote no commit to `{reference}`."
        )),
    }
}

/// `WorktreeEntry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: String,
    /// None when detached.
    pub branch: Option<String>,
    pub head: Option<String>,
}

/// `listWorktrees(repoPath)`: `git worktree list --porcelain`, parsed.
pub async fn list_worktrees(repo_path: &str) -> Result<Vec<WorktreeEntry>, String> {
    let listed = run(&["worktree", "list", "--porcelain"], repo_path).await?;
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for line in listed.split('\n') {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(done) = current.take() {
                worktrees.push(done);
            }
            current = Some(WorktreeEntry {
                path: normalize(path),
                branch: None,
                head: None,
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                entry.head = Some(head.to_owned());
            } else if let Some(branch) = line.strip_prefix("branch ") {
                entry.branch = Some(
                    branch
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch)
                        .to_owned(),
                );
            } else if line == "detached" {
                entry.branch = None;
            }
        }
    }
    if let Some(done) = current.take() {
        worktrees.push(done);
    }
    Ok(worktrees)
}

/// `isAncestor(repoPath, ancestor, descendant)`: a non-zero exit is "not an ancestor", whatever
/// the reason.
pub async fn is_ancestor(repo_path: &str, ancestor: &str, descendant: &str) -> bool {
    run(
        &["merge-base", "--is-ancestor", ancestor, descendant],
        repo_path,
    )
    .await
    .is_ok()
}

/// `RebaseOutcome`'s failure: why, and the files it stopped on where it stopped on a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebaseRefused {
    pub error: String,
    pub conflicts: Vec<String>,
}

impl RebaseRefused {
    fn plain(error: String) -> Self {
        Self {
            error,
            conflicts: Vec::new(),
        }
    }
}

/// `RebaseOptions`: EO's own worktree for the item, and the commit to replay after.
#[derive(Default, Clone, Copy)]
pub struct RebaseOptions<'a> {
    pub worktree_path: Option<&'a str>,
    pub from: Option<&'a str>,
    pub signal: Option<&'a AbortSignal>,
}

/// `rebaseOntoBase(repoPath, branch, baseBranch, options)`: `branch` rebased onto `baseBranch`
/// without ever checking it out in `repoPath` itself (EO-10, EO-156): in EO's own worktree for
/// the item where that is what holds it, in a throwaway worktree where nothing does, and nowhere
/// else.
pub async fn rebase_onto_base(
    repo_path: &str,
    branch: &str,
    base_branch: &str,
    options: RebaseOptions<'_>,
) -> Result<String, RebaseRefused> {
    let running = GitOptions::cancelled_by(options.signal);
    let entries = list_worktrees(repo_path).await.unwrap_or_default();
    let ours = options
        .worktree_path
        .and_then(|own| entries.iter().find(|entry| same_path(&entry.path, own)));
    let holder = entries
        .iter()
        .find(|entry| entry.branch.as_deref() == Some(branch));

    if let Some(holder) = holder
        && same_path(&holder.path, repo_path)
    {
        return Err(RebaseRefused::plain(format!(
            "`{branch}` is checked out in {} itself, and EO will not rebase there — that is the shared checkout another ticket's send may still be using. Check something else out there, then reply to retry.",
            code_span(repo_path)
        )));
    }
    if let Some(holder) = holder
        && !ours.is_some_and(|ours| same_path(&holder.path, &ours.path))
    {
        let own = options
            .worktree_path
            .map_or(String::new(), |own| format!(" ({})", code_span(own)));
        return Err(RebaseRefused::plain(format!(
            "`{branch}` is checked out at {}, which is not EO's worktree for this ticket{own}. EO will not rebase in a checkout it did not create — that would move somebody else's HEAD and rewrite their working tree. Remove that worktree, or move it back where EO expects it, then reply to retry.",
            code_span(&holder.path)
        )));
    }
    if let Some(holder) = holder {
        if is_git_repo(&holder.path).await {
            return rebase_in(&holder.path, branch, base_branch, options.from, &running).await;
        }
    } else if let Some(ours) = ours
        && rebase_in_progress(&ours.path).await
    {
        return Err(RebaseRefused::plain(mid_rebase_refusal(
            &ours.path,
            branch,
            base_branch,
        )));
    }

    let directory = match make_temp_directory("eo-rebase-") {
        Ok(directory) => directory,
        Err(error) => return Err(RebaseRefused::plain(error)),
    };
    let outcome = async {
        if let Err(error) = git(&["worktree", "add", &directory, branch], repo_path, &running).await
        {
            return Err(RebaseRefused::plain(format!(
                "Could not create a temporary worktree to rebase `{branch}` onto `{base_branch}`: {}",
                code_span(&error)
            )));
        }
        let rebased = rebase_in(&directory, branch, base_branch, options.from, &running).await;
        let _ = run(&["worktree", "remove", "--force", &directory], repo_path).await;
        rebased
    }
    .await;
    let _ = std::fs::remove_dir_all(&directory);
    outcome
}

/// `mkdtemp(join(tmpdir(), prefix))`.
fn make_temp_directory(prefix: &str) -> Result<String, String> {
    let base = std::env::temp_dir();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    for attempt in 0..100u128 {
        let mut state = seed
            ^ (u128::from(std::process::id()) << 64)
            ^ attempt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut suffix = String::new();
        for _ in 0..6 {
            let index = usize::try_from(state % LETTERS.len() as u128).unwrap_or_default();
            suffix.push(char::from(LETTERS.get(index).copied().unwrap_or(b'x')));
            state /= LETTERS.len() as u128;
            state = state.wrapping_add(attempt.wrapping_mul(31));
        }
        let path = base.join(format!("{prefix}{suffix}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path.to_string_lossy().into_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(node_fs_message(
                    &error,
                    "mkdtemp",
                    &format!("{}{prefix}XXXXXX", base.to_string_lossy()),
                ));
            }
        }
    }
    Err(format!(
        "EEXIST: file already exists, mkdtemp '{}{prefix}XXXXXX'",
        base.to_string_lossy()
    ))
}

/// `midRebaseRefusal(directory, branch, baseBranch)`.
fn mid_rebase_refusal(directory: &str, branch: &str, base_branch: &str) -> String {
    format!(
        "The worktree at {} has a rebase stopped part-way through — or a `git am`, which parks its work in the same place — so EO did not rebase `{branch}` onto `{base_branch}` over the top of it. That state is somebody's half-finished work, conflicts resolved and commits picked, and EO will not discard it to make room for its own. Finish it (`--continue`) or drop it (`--abort`), then reply to retry.",
        code_span(directory)
    )
}

/// `rebaseIn(directory, branch, baseBranch, from, running)`: the rebase, in a worktree that has
/// `branch` checked out, taken back where it stopped part-way.
async fn rebase_in(
    directory: &str,
    branch: &str,
    base_branch: &str,
    from: Option<&str>,
    running: &GitOptions,
) -> Result<String, RebaseRefused> {
    if rebase_in_progress(directory).await {
        return Err(RebaseRefused::plain(mid_rebase_refusal(
            directory,
            branch,
            base_branch,
        )));
    }
    let args: Vec<&str> = match from {
        None => vec!["rebase", base_branch],
        Some(from) => vec!["rebase", "--onto", base_branch, from],
    };
    let error = match git(&args, directory, running).await {
        Ok(stdout) => return Ok(stdout),
        Err(error) => error,
    };
    if !rebase_in_progress(directory).await {
        return Err(RebaseRefused::plain(format!(
            "Rebasing `{branch}` onto `{base_branch}` failed: {}",
            code_span(&error)
        )));
    }
    let conflicts = run(&["diff", "--name-only", "--diff-filter=U"], directory)
        .await
        .map(|unmerged| {
            unmerged
                .split('\n')
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let error = match run(&["rebase", "--abort"], directory).await {
        Ok(_) => format!(
            "Rebasing `{branch}` onto `{base_branch}` failed and was aborted: {}",
            code_span(&error)
        ),
        Err(aborted) => format!(
            "Rebasing `{branch}` onto `{base_branch}` failed, and aborting it afterwards failed too — {} is still mid-rebase: {} ({})",
            code_span(directory),
            code_span(&error),
            code_span(&aborted)
        ),
    };
    Err(RebaseRefused { error, conflicts })
}

/// `rebaseInProgress(directory)`: a rebase, or an `am`, stopped part-way in this worktree.
async fn rebase_in_progress(directory: &str) -> bool {
    for state in ["rebase-merge", "rebase-apply"] {
        if let Ok(path) = run(&["rev-parse", "--git-path", state], directory).await
            && !path.is_empty()
            && std::path::Path::new(&resolve_from(directory, &path)).exists()
        {
            return true;
        }
    }
    false
}

/// `path.resolve(base, path)`.
pub fn resolve_from(base: &str, path: &str) -> String {
    if path.starts_with('/') {
        resolve(path)
    } else {
        resolve(&format!("{base}/{path}"))
    }
}

// ── Paths, as `node:path` spells them (posix) ───────────────────────────────────────────

/// `path.normalize(path)`.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let mut joined = parts.join("/");
    if joined.is_empty() && !absolute {
        joined.push('.');
    }
    if trailing && !joined.is_empty() && joined != "." {
        joined.push('/');
    }
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// `path.join(...parts)`.
pub fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    if joined.is_empty() {
        return ".".to_owned();
    }
    normalize(&joined.join("/"))
}

/// `path.resolve(path)` against the working directory.
pub fn resolve(path: &str) -> String {
    if path.starts_with('/') {
        let resolved = normalize(path);
        return resolved
            .strip_suffix('/')
            .filter(|rest| !rest.is_empty())
            .map_or(resolved.clone(), str::to_owned);
    }
    let cwd = std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".to_owned());
    resolve(&format!("{cwd}/{path}"))
}

/// `path.dirname(path)`.
pub fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return if path.starts_with('/') { "/" } else { "." }.to_owned();
    }
    match trimmed.rfind('/') {
        None => ".".to_owned(),
        Some(0) => "/".to_owned(),
        Some(at) => trimmed[..at].trim_end_matches('/').to_owned(),
    }
}

/// `path.basename(path)`.
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    trimmed
        .rfind('/')
        .map_or(trimmed, |at| &trimmed[at + 1..])
        .to_owned()
}

/// `path.isAbsolute(path)`.
pub fn is_absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
}

/// `canonicalPath(path)`: `realpathSync.native`, else `resolve`.
pub fn canonical_path(path: &str) -> String {
    std::fs::canonicalize(path).map_or_else(
        |_| resolve(path),
        |real| strip_verbatim(&real).to_string_lossy().into_owned(),
    )
}

/// What `realpathSync.native` would print: no `\\?\` prefix on Windows.
fn strip_verbatim(path: &Path) -> PathBuf {
    let mut components = path.components();
    match components.next() {
        Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim() => {
            let text = path.to_string_lossy();
            PathBuf::from(text.trim_start_matches(r"\\?\"))
        }
        _ => path.to_path_buf(),
    }
}

/// `samePath(a, b)`.
pub fn same_path(a: &str, b: &str) -> bool {
    let left = canonical_path(a);
    let right = canonical_path(b);
    if cfg!(windows) {
        left.to_lowercase() == right.to_lowercase()
    } else {
        left == right
    }
}

/// `codeSpan(text)`, the gated port's.
pub fn code_span(text: &str) -> String {
    desktop_codespan_rs::port::code_span(text.to_owned()).unwrap_or_default()
}

/// `error.message` of a Node `fs` call that failed, as `describeError` hands it to `codeSpan`:
/// `CODE: description, syscall 'path'`.
pub fn node_fs_message(error: &std::io::Error, syscall: &str, path: &str) -> String {
    eo_core::core::supervisor::folder_kind::node_fs_message(error, syscall, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_spelled_as_node_spells_them() {
        assert_eq!(join(&["/a/b/", "C-1"]), "/a/b/C-1");
        assert_eq!(join(&["/a", "..", "b"]), "/b");
        assert_eq!(normalize("/a//b/./c/"), "/a/b/c/");
        assert_eq!(dirname("/a/b/c"), "/a/b");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(basename("/a/b/c/"), "c");
        assert_eq!(resolve("/a/b/"), "/a/b");
    }
}
