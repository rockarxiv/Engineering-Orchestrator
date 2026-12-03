//! Where a dependency's pull request stands (EO-10, KAN-42), as stacking reads it
//! (`forge/mergeState.ts`' `resolveMergeState`, rust/W8.md P1b): what the forge says first —
//! `gh pr list` or `glab mr list` for the branch, the forge named on the repository or guessed
//! from its remote — and where that cannot be asked, whether the branch's fetched tip is already
//! on the remote base branch. The git fallback never says `closed`.
//!
//! The forge's CLI is run here as `forge/cli.ts`' `createCliRunner` runs it (no shell, the
//! non-interactive environment, the search PATH, a hidden window, two minutes), for the one
//! command stacking asks; the forge's own port (P2a) is the rest of that file.

use std::process::Stdio;
use std::time::Duration;

use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::Value;

use super::git;
use super::remote_ref::{RemoteRefResolution, resolve_remote_ref};

/// `MergeState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeState {
    Merged,
    Open,
    Closed,
}

impl MergeState {
    /// The word the TypeScript's value is.
    pub fn word(self) -> &'static str {
        match self {
            Self::Merged => "merged",
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }
}

/// `NON_INTERACTIVE_ENV` (`forge/cli.ts`).
const NON_INTERACTIVE_ENV: [(&str, &str); 11] = [
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_PAGER", ""),
    ("GH_PROMPT_DISABLED", "1"),
    ("GLAB_PAGER", ""),
    ("PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "echo"),
    ("SSH_ASKPASS", "echo"),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// `createCliRunner()`'s timeout.
const CLI_TIMEOUT_MS: u64 = 120_000;

/// `createCliRunner()`'s `maxBuffer`.
const MAX_BUFFER: usize = 8 * 1024 * 1024;

/// `createCliRunner()(cli, args, cwd, { signal })`: its trimmed stdout where it exited 0.
async fn run_cli(
    cli: &str,
    args: &[String],
    cwd: &str,
    signal: Option<&AbortSignal>,
) -> Option<String> {
    let mut command = tokio::process::Command::new(cli);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in NON_INTERACTIVE_ENV {
        command.env(name, value);
    }
    command.env(
        "PATH",
        eo_process::search_path::search_path(&eo_process::search_path::SearchPathOptions::default()),
    );
    eo_process::sys::hide_window(&mut command);
    if signal.is_some_and(AbortSignal::aborted) {
        return None;
    }
    let child = command.spawn().ok()?;
    let aborted = async {
        match signal {
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    let output = tokio::select! {
        output = child.wait_with_output() => output.ok()?,
        () = aborted => return None,
        () = tokio::time::sleep(Duration::from_millis(CLI_TIMEOUT_MS)) => return None,
    };
    if !output.status.success() || output.stdout.len() > MAX_BUFFER {
        return None;
    }
    Some(eo_core::ported::js_trim(&String::from_utf8_lossy(&output.stdout)).to_owned())
}

/// `FORGE_COMMANDS[forge].find(branch)`.
fn find_args(forge: &str, branch: &str) -> Vec<String> {
    let args: Vec<&str> = if forge == "github" {
        vec![
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "all",
            "--json",
            "url,state",
            "--limit",
            "1",
        ]
    } else {
        vec![
            "mr",
            "list",
            "--source-branch",
            branch,
            "--all",
            "--output",
            "json",
        ]
    };
    args.into_iter().map(str::to_owned).collect()
}

/// `FORGE_COMMANDS[forge].parseFind(stdout)`'s state: the first entry with a url.
fn parse_find_state(forge: &str, stdout: &str) -> Option<String> {
    let trimmed = eo_core::ported::js_trim(stdout);
    if trimmed.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(trimmed).ok()?;
    let entries = match parsed {
        Value::Array(entries) => entries,
        other => vec![other],
    };
    entries.into_iter().find_map(|entry| {
        let Value::Object(fields) = entry else {
            return None;
        };
        let string = |value: Option<&Value>| match value {
            None | Some(Value::Null) => String::new(),
            Some(value) => eo_js::Js::of(value).to_js_string(),
        };
        let url = if forge == "github" {
            string(fields.get("url"))
        } else {
            match fields.get("web_url") {
                None | Some(Value::Null) => string(fields.get("url")),
                web => string(web),
            }
        };
        (!url.is_empty()).then(|| string(fields.get("state")))
    })
}

/// `normaliseForgeState(raw)`.
fn normalise_forge_state(raw: &str) -> Option<MergeState> {
    match raw.to_lowercase().as_str() {
        "merged" => Some(MergeState::Merged),
        "open" | "opened" => Some(MergeState::Open),
        "closed" => Some(MergeState::Closed),
        _ => None,
    }
}

/// `guessForgeFromRemote(repoPath, remote)`: the forge the remote's host names, or none.
pub async fn guess_forge_from_remote(repo_path: &str, remote: &str) -> Option<String> {
    let url = git::remote_url(repo_path, remote).await.ok()?;
    let parsed = desktop_packs_developer_forge_rs::port::parse_remote_url(url).ok()?;
    let host = parsed["host"].as_str().unwrap_or_default().to_owned();
    desktop_packs_developer_forge_rs::port::guess_forge(host)
        .ok()?
        .as_str()
        .map(str::to_owned)
}

/// `ResolveMergeStateInput`.
pub struct MergeStateInput<'a> {
    pub repo_path: &'a str,
    pub branch: &'a str,
    pub base_branch: &'a str,
    pub remote: &'a str,
    /// The forge named on the repository, or none to guess it from the remote.
    pub forge_kind: Option<&'a str>,
    pub signal: Option<&'a AbortSignal>,
}

/// `resolveMergeState(input)`.
pub async fn resolve_merge_state(input: &MergeStateInput<'_>) -> MergeState {
    let forge = match input.forge_kind {
        Some(kind) => Some(kind.to_owned()),
        None => guess_forge_from_remote(input.repo_path, input.remote).await,
    };
    if let Some(forge) = forge {
        let cli = if forge == "github" { "gh" } else { "glab" };
        if let Some(stdout) = run_cli(
            cli,
            &find_args(&forge, input.branch),
            input.repo_path,
            input.signal,
        )
        .await
            && let Some(state) =
                parse_find_state(&forge, &stdout).and_then(|state| normalise_forge_state(&state))
        {
            return state;
        }
    }
    git_fallback(input).await
}

/// `gitFallback(repoPath, remote, branch, baseBranch)`: merged where the dependency's fetched tip
/// is on the remote base branch, open otherwise, a fetch that fails included.
async fn git_fallback(input: &MergeStateInput<'_>) -> MergeState {
    let base = resolve_remote_ref(
        input.repo_path,
        input.remote,
        input.base_branch,
        input.signal,
    )
    .await;
    let base_ref = match base {
        RemoteRefResolution::Remote { reference, .. } => reference,
        _ => input.base_branch.to_owned(),
    };
    let Ok((_, commit)) =
        git::fetch_branch(input.repo_path, input.remote, input.branch, input.signal).await
    else {
        return MergeState::Open;
    };
    if git::is_ancestor(input.repo_path, &commit, &base_ref).await {
        MergeState::Merged
    } else {
        MergeState::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forges_answer_is_read_as_the_typescript_reads_it() {
        assert_eq!(
            parse_find_state("github", r#"[{"url":"https://x/1","state":"MERGED"}]"#).as_deref(),
            Some("MERGED")
        );
        assert_eq!(
            parse_find_state("gitlab", r#"[{"web_url":"https://x/1","state":"opened"}]"#)
                .as_deref(),
            Some("opened")
        );
        assert_eq!(parse_find_state("github", "[]"), None);
        assert_eq!(parse_find_state("github", "not json"), None);
        assert_eq!(normalise_forge_state("Opened"), Some(MergeState::Open));
        assert_eq!(normalise_forge_state("draft"), None);
        assert_eq!(find_args("github", "eo/X-1")[3], "eo/X-1");
    }
}
