//! Where a dependency's pull request stands (EO-10, KAN-42), as stacking reads it
//! (`forge/mergeState.ts`' `resolveMergeState`, rust/W8.md P1b): what the forge says first —
//! `gh pr list` or `glab mr list` for the branch, the forge named on the repository or guessed
//! from its remote — and where that cannot be asked, whether the branch's fetched tip is already
//! on the remote base branch. The git fallback never says `closed`.
//!
//! The forge's CLI is run through the forge's own runner (`crate::forge::cli`, rust/W8.md P2a),
//! as `forge/cli.ts`' `createCliRunner` runs it. Also `forgePullRequestState`, which the pull
//! request step asks of a recorded pull request (EO-445).

use eo_core::core::supervisor::side_call_slots::AbortSignal;

use crate::forge::cli;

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

/// `normaliseForgeState(raw)`.
pub fn normalise_forge_state(raw: &str) -> Option<MergeState> {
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
    if let Some(found) = forge_pull_request_state(input).await {
        return found.1;
    }
    git_fallback(input).await
}

/// `forgePullRequestState({ repoPath, branch, remote, forgeKind, signal })`: the url and state of
/// the branch's pull request as the forge answers, or none where it could not be asked or did not
/// answer with one in a state EO recognises.
pub async fn forge_pull_request_state(input: &MergeStateInput<'_>) -> Option<(String, MergeState)> {
    let forge = match input.forge_kind {
        Some(kind) => kind.to_owned(),
        None => guess_forge_from_remote(input.repo_path, input.remote).await?,
    };
    let result = cli::run_cli(
        cli::cli_for(&forge),
        &cli::find_args(&forge, input.branch, false),
        input.repo_path,
        input.signal,
    )
    .await;
    if !result.ok {
        return None;
    }
    let found = cli::parse_find(&forge, &result.stdout)?;
    normalise_forge_state(&found.state).map(|state| (found.url, state))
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
    fn a_forges_state_is_read_as_the_typescript_reads_it() {
        assert_eq!(normalise_forge_state("Opened"), Some(MergeState::Open));
        assert_eq!(normalise_forge_state("MERGED"), Some(MergeState::Merged));
        assert_eq!(normalise_forge_state("draft"), None);
    }
}
