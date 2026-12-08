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

/// `showFile(repoPath, ref, path)`: one file's contents at a ref (F-06).
pub async fn show_file(repo_path: &str, reference: &str, path: &str) -> GitOutcome {
    run(&["show", &format!("{reference}:{path}")], repo_path).await
}

/// `listTree(repoPath, ref, path)`: what is under a directory at a ref.
pub async fn list_tree(repo_path: &str, reference: &str, path: &str) -> GitOutcome {
    run(
        &["ls-tree", "-r", "--name-only", reference, "--", path],
        repo_path,
    )
    .await
}

/// `commitsAhead(repoPath, base, branch)`: how many commits `branch` has that `base` does not,
/// or why git could not say.
pub async fn commits_ahead(repo_path: &str, base: &str, branch: &str) -> Result<f64, String> {
    let counted = run(
        &["rev-list", "--count", &format!("{base}..{branch}")],
        repo_path,
    )
    .await?;
    let count = super::verify::parse_int(&counted);
    if count.is_nan() {
        return Err(format!(
            "`git rev-list --count {base}..{branch}` printed \"{counted}\", which is not a number."
        ));
    }
    Ok(count)
}

/// `PushDestination`: the fingerprint of where a push goes, and how many URLs it goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushDestination {
    pub fingerprint: String,
    pub urls: usize,
}

/// `PushOutcome`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed {
        updated: Option<String>,
        destination: Option<PushDestination>,
    },
    Refused {
        error: String,
        diverged: bool,
        lease_refused: bool,
    },
}

/// `PushLease`: the commit EO recorded pushing, and the fingerprint of where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushLease {
    pub commit: String,
    pub destination: String,
}

/// What one git told a caller that reads it whole: its exit, both streams untrimmed, and whether
/// it was stopped (`error.killed`).
struct RawGit {
    ok: bool,
    stdout: String,
    stderr: String,
    killed: bool,
}

/// `execFileAsync("git", composeGitArgs(args), { cwd, env: { ...process.env, ...env }, timeout,
/// signal })`, read whole.
async fn git_raw(
    args: &[&str],
    cwd: &str,
    env: &[(&str, &str)],
    timeout_ms: u64,
    signal: Option<&AbortSignal>,
) -> RawGit {
    let argv = compose_git_args(args);
    let mut command = tokio::process::Command::new("git");
    command
        .args(&argv)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    ENVIRONMENT.with(|held| {
        for (name, value) in held.borrow().iter() {
            command.env(name, value);
        }
    });
    for (name, value) in env {
        command.env(name, value);
    }
    eo_process::sys::hide_window(&mut command);
    let stopped = RawGit {
        ok: false,
        stdout: String::new(),
        stderr: String::new(),
        killed: true,
    };
    if signal.is_some_and(AbortSignal::aborted) {
        return stopped;
    }
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return RawGit {
                ok: false,
                stdout: String::new(),
                stderr: String::new(),
                killed: false,
            }
            .with_message(error.to_string());
        }
    };
    let aborted = async {
        match signal {
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    let output = tokio::select! {
        output = child.wait_with_output() => output,
        () = aborted => return stopped,
        () = tokio::time::sleep(Duration::from_millis(timeout_ms)) => return stopped,
    };
    match output {
        Ok(output) => RawGit {
            ok: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            killed: false,
        },
        Err(error) => RawGit {
            ok: false,
            stdout: String::new(),
            stderr: String::new(),
            killed: false,
        }
        .with_message(error.to_string()),
    }
}

impl RawGit {
    /// A spawn that failed says so on stderr, where a caller reading `stderr` finds it.
    fn with_message(mut self, message: String) -> Self {
        self.stderr = message;
        self
    }
}

/// `pushBranch(repoPath, remote, branch, options)`: one plain `git push --porcelain` of the
/// commit the branch is at, by the remote's name, never forced; with `lease`, over EO's own last
/// push only, and only in the ordinary case (EO-910).
pub async fn push_branch(
    repo_path: &str,
    remote: &str,
    branch: &str,
    lease: Option<&PushLease>,
    signal: Option<&AbortSignal>,
) -> PushOutcome {
    let head = run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
        repo_path,
    )
    .await;
    let commit = match head {
        Ok(head) if is_object_name(&head) => head,
        _ => {
            return PushOutcome::Refused {
                error: format!("There is no branch \"{branch}\" to push."),
                diverged: false,
                lease_refused: false,
            };
        }
    };
    let read = read_push_destination(repo_path, remote).await;
    let destination = read.as_ref().map(|(fingerprint, urls)| PushDestination {
        fingerprint: fingerprint.clone(),
        urls: urls.len(),
    });
    if let Some(lease) = lease {
        let refused = |error: String| PushOutcome::Refused {
            error,
            diverged: false,
            lease_refused: true,
        };
        let ordinary = read.as_ref().is_some_and(|(fingerprint, urls)| {
            urls.len() == 1 && *fingerprint == lease.destination
        });
        if !ordinary {
            return refused(format!(
                "\"{branch}\" was not pushed over EO's own last push: the remote is no longer the one EO pushed it to."
            ));
        }
        let submodules = list_tree(repo_path, &commit, ".gitmodules").await;
        if !submodules.is_ok_and(|listed| listed.is_empty()) {
            return refused(format!(
                "\"{branch}\" was not pushed over EO's own last push: it has submodules."
            ));
        }
    }
    let leased = lease.map(|lease| format!("--force-with-lease={branch}:{}", lease.commit));
    let refspec = format!("{commit}:refs/heads/{branch}");
    let mut args = vec!["push", "--porcelain"];
    if let Some(leased) = &leased {
        args.push(leased);
    }
    args.extend([remote, refspec.as_str()]);
    let pushed = git_raw(
        &args,
        repo_path,
        &NON_INTERACTIVE_GIT_ENV,
        NETWORK_TIMEOUT_MS,
        signal,
    )
    .await;
    if pushed.ok {
        let _ = run(
            &["config", &format!("branch.{branch}.remote"), remote],
            repo_path,
        )
        .await;
        let _ = run(
            &[
                "config",
                &format!("branch.{branch}.merge"),
                &format!("refs/heads/{branch}"),
            ],
            repo_path,
        )
        .await;
        let urls = read.as_ref().map_or(0, |(_, urls)| urls.len());
        let to = lines_of(&pushed.stdout)
            .filter(|line| line.starts_with("To "))
            .count();
        let flags: Vec<char> = pushed_ref_lines(&pushed.stdout, &refspec)
            .into_iter()
            .map(|(flag, _)| flag)
            .collect();
        let readable = urls > 0 && to == urls && flags.len() == urls;
        let moved = readable
            && flags.iter().all(|flag| " +*=".contains(*flag))
            && flags.iter().any(|flag| *flag != '=');
        return PushOutcome::Pushed {
            updated: moved.then_some(commit),
            destination,
        };
    }
    let refs = pushed_ref_lines(&pushed.stdout, &refspec);
    let lines: Vec<&str> = lines_of(&pushed.stdout).collect();
    let plain = lines.iter().filter(|line| line.starts_with("To ")).count() == 1
        && lines
            .iter()
            .filter(|line| line.encode_utf16().count() > 2 && line.chars().nth(1) == Some('\t'))
            .count()
            == 1;
    let only = (plain && refs.len() == 1 && refs[0].0 == '!').then(|| refs[0].1.clone());
    let stderr = eo_core::ported::js_trim(&pushed.stderr).to_owned();
    let silent = if pushed.killed {
        format!(
            "`git push` to {remote} was stopped before it finished: it timed out, or the step was cancelled."
        )
    } else {
        format!("`git push` to {remote} failed without saying why.")
    };
    let mut said = vec![if stderr.is_empty() { silent } else { stderr }];
    said.extend(
        refs.iter()
            .map(|(flag, summary)| format!("{flag} {summary}")),
    );
    PushOutcome::Refused {
        error: said.join("\n"),
        diverged: only.as_deref().is_some_and(|only| {
            only == "[rejected] (non-fast-forward)" || only == "[rejected] (fetch first)"
        }),
        lease_refused: only.as_deref() == Some("[rejected] (stale info)"),
    }
}

/// `/^[0-9a-f]{40,64}$/`.
fn is_object_name(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `stdout.split("\n").map((line) => line.replace(/\r$/, ""))`.
fn lines_of(stdout: &str) -> impl Iterator<Item = &str> {
    stdout
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// `pushedRefLines(stdout, refspec)`: each push URL's flag and summary for the pushed ref.
fn pushed_ref_lines(stdout: &str, refspec: &str) -> Vec<(char, String)> {
    lines_of(stdout)
        .filter_map(|line| {
            if line.encode_utf16().count() <= 2 {
                return None;
            }
            let mut chars = line.chars();
            let flag = chars.next()?;
            if chars.next()? != '\t' {
                return None;
            }
            let rest = chars.as_str();
            if rest.split('\t').next()? != refspec {
                return None;
            }
            Some((flag, utf16_tail(rest, refspec.len() + 1)))
        })
        .collect()
}

/// `text.slice(from)`, in UTF-16 code units past an ASCII prefix.
fn utf16_tail(text: &str, from: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().skip(from).collect();
    String::from_utf16_lossy(&units)
}

/// `pushUrls(repoPath, remote)`: the push URLs exactly as git wrote them, or none where any is
/// unreadable.
async fn push_urls(repo_path: &str, remote: &str) -> Option<Vec<String>> {
    let listed = git(
        &["remote", "get-url", "--push", "--all", remote],
        repo_path,
        &GitOptions {
            untrimmed: true,
            ..GitOptions::default()
        },
    )
    .await
    .ok()?;
    let urls = listed.strip_suffix('\n')?;
    if urls
        .chars()
        .any(|c| matches!(c, '\u{0}'..='\u{9}' | '\u{b}'..='\u{1f}' | '\u{7f}'))
        || urls.split('\n').any(str::is_empty)
    {
        return None;
    }
    Some(urls.split('\n').map(str::to_owned).collect())
}

/// `readPushDestination(repoPath, remote)`: the fingerprint and the push URLs, or none.
async fn read_push_destination(repo_path: &str, remote: &str) -> Option<(String, Vec<String>)> {
    let urls = push_urls(repo_path, remote).await;
    let checkout = git(
        &["rev-parse", "--show-toplevel"],
        repo_path,
        &GitOptions {
            untrimmed: true,
            ..GitOptions::default()
        },
    )
    .await;
    let urls = urls?;
    let checkout = checkout.ok()?;
    let root = checkout.strip_suffix('\n')?;
    if root.is_empty()
        || root
            .chars()
            .any(|c| matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'))
    {
        return None;
    }
    Some((push_fingerprint(root, &urls), urls))
}

/// `pushFingerprint(checkout, urls)`.
pub fn push_fingerprint(checkout: &str, urls: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{checkout}\0{}", urls.join("\n")).as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256:{hex}")
}

/// `pushDestination(repoPath, remote)`.
pub async fn push_destination(repo_path: &str, remote: &str) -> Option<PushDestination> {
    read_push_destination(repo_path, remote)
        .await
        .map(|(fingerprint, urls)| PushDestination {
            fingerprint,
            urls: urls.len(),
        })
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
pub fn make_temp_directory(prefix: &str) -> Result<String, String> {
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
    if cfg!(windows) {
        return eo_core::node_path::win32::resolve(&[base, path]);
    }
    if path.starts_with('/') {
        resolve(path)
    } else {
        resolve(&format!("{base}/{path}"))
    }
}

// ── Paths, as `node:path` spells them ───────────────────────────────────────────────────
//
// POSIX's here, and on Windows Node's win32 ones (`eo_core::node_path`), as Electron's `path`
// was there: a `C:\` path is absolute, and `\` separates as `/` does.

/// `path.normalize(path)`.
pub fn normalize(path: &str) -> String {
    if cfg!(windows) {
        return eo_core::node_path::win32::normalize(path);
    }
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
    if cfg!(windows) {
        return eo_core::node_path::win32::join(parts);
    }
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
    if cfg!(windows) {
        return eo_core::node_path::win32::resolve(&[path]);
    }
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
    if cfg!(windows) {
        return eo_core::node_path::win32::dirname(path).to_owned();
    }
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
    if cfg!(windows) {
        return eo_core::node_path::win32::basename(path).to_owned();
    }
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
