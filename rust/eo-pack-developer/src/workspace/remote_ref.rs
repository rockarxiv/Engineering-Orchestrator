//! `workspace/remoteRef.ts`: a branch a person named, looked for on the remote (EO-365).

use eo_core::core::supervisor::side_call_slots::AbortSignal;

use super::git;

/// `RemoteRefResolution`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRefResolution {
    /// The remote-tracking ref to cut from, and why it could not be confirmed, where it could not.
    Remote {
        reference: String,
        unconfirmed: Option<String>,
    },
    NoRemote,
    Unresolved(String),
}

/// `resolveRemoteRef(repoPath, remote, branch)`.
pub async fn resolve_remote_ref(
    repo_path: &str,
    remote: &str,
    branch: &str,
    signal: Option<&AbortSignal>,
) -> RemoteRefResolution {
    if git::remote_url(repo_path, remote).await.is_err() {
        return RemoteRefResolution::NoRemote;
    }
    let fetched = git::fetch_branch(repo_path, remote, branch, signal).await;
    let reference = format!("{remote}/{branch}");
    match fetched {
        Ok(_) => RemoteRefResolution::Remote {
            reference,
            unconfirmed: None,
        },
        Err(error) => {
            if git::ref_exists(repo_path, &reference).await {
                RemoteRefResolution::Remote {
                    reference,
                    unconfirmed: Some(error),
                }
            } else {
                RemoteRefResolution::Unresolved(format!(
                    "`git fetch {remote} {branch}` failed: {error}"
                ))
            }
        }
    }
}
