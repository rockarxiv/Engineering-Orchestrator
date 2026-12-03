//! A repository's forge, as its git remote says it: the git kind's `forgePath`
//! (`packs/developer/workspace/gitKind.ts`, EO-857), `parseRemoteUrl` and `guessForge`
//! (`packs/developer/forge/remote.ts`).
//!
//! These are the developer pack's, which the core reaches through the workspace kinds' registry
//! in the TypeScript (`forgePathOf`). The core here has no registry of kinds yet, so they are
//! asked of the one kind that answers them, by its slug ([`super::context::GIT_WORKTREE_KIND`]);
//! W5 moves the pack's run-time surface behind its own seam (rust/CORE.md §2).

use std::path::Path;

use super::context::WorkspaceRow;

/// `git remote get-url <remote>` in `repo_path`, trimmed: `remoteUrl`, as `git()` runs it (no
/// shell, the window hidden, `core.longpaths` on Windows). `None` for anything but success.
pub async fn remote_url(repo_path: &str, remote: &str) -> Option<String> {
    let mut command = tokio::process::Command::new("git");
    if eo_process::Platform::current() == eo_process::Platform::Win32 {
        command.args(["-c", "core.longpaths=true"]);
    }
    command
        .args(["remote", "get-url", remote])
        .current_dir(Path::new(repo_path))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    eo_process::sys::hide_window(&mut command);
    let output = command.output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    Some(crate::ported::js_trim(&String::from_utf8_lossy(&output.stdout)).to_owned())
}

/// `forgePathOf(workspace)`: the path its forge remote names, or `None` where the kind has no
/// forge, the remote is missing, or it names no forge path.
pub async fn forge_path_of(workspace: &WorkspaceRow) -> Option<String> {
    if !workspace.is_git() {
        return None;
    }
    let repo_path = workspace.text("repoPath")?;
    let remote = workspace.text("forgeRemote").unwrap_or("origin");
    let url = remote_url(repo_path, remote).await?;
    parse_remote_url(&url).map(|(_, path)| path)
}

/// `parseRemoteUrl(url)`: `(host, path)`, the host lower-cased and the path without its leading
/// and trailing slashes or `.git`; `None` for what is not a remote a forge can act on.
pub fn parse_remote_url(url: &str) -> Option<(String, String)> {
    let trimmed = crate::ported::js_trim(url);
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains("://")
        && let Some((host, path)) = scp_like(trimmed)
    {
        return normalise(host, path);
    }
    let (host, path) = url_parts(trimmed)?;
    if host.is_empty() {
        return None;
    }
    normalise(&host, &path)
}

/// `/^(?:([^@/]+)@)?([^/:]+):(?!\/)(.+)$/`: the host and the path of `user@host:path`.
fn scp_like(text: &str) -> Option<(&str, &str)> {
    let host_and_path = |rest: &str| -> Option<(usize, usize)> {
        let colon = rest.find(':')?;
        let host = &rest[..colon];
        if host.is_empty() || host.contains('/') {
            return None;
        }
        let path = &rest[colon + 1..];
        if path.is_empty() || path.starts_with('/') || path.contains('\n') {
            return None;
        }
        Some((colon, colon + 1))
    };
    if let Some(at) = text.find('@') {
        let user = &text[..at];
        if !user.is_empty() && !user.contains('/') {
            let rest = &text[at + 1..];
            if let Some((colon, start)) = host_and_path(rest) {
                return Some((&rest[..colon], &rest[start..]));
            }
        }
    }
    let (colon, start) = host_and_path(text)?;
    Some((&text[..colon], &text[start..]))
}

/// `new URL(text)`'s `hostname` and `pathname`, for what a remote can be: a scheme, `//`, an
/// optional `user@`, a host with an optional port, then the path up to a `?` or `#`.
fn url_parts(text: &str) -> Option<(String, String)> {
    let (scheme, rest) = text.split_once(':')?;
    let mut letters = scheme.chars();
    if !letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let special = matches!(
        scheme.as_str(),
        "http" | "https" | "ws" | "wss" | "ftp" | "file"
    );
    let rest = if special {
        rest.replace('\\', "/")
    } else {
        rest.to_owned()
    };
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let after = &rest[end..];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map_or(host_port, |close| &host_port[..=close])
    } else {
        host_port
            .rsplit_once(':')
            .map_or(host_port, |(host, _)| host)
    };
    let host = if special {
        host.to_lowercase()
    } else {
        host.to_owned()
    };
    let path_end = after.find(['?', '#']).unwrap_or(after.len());
    let path = &after[..path_end];
    let path = if special && path.is_empty() {
        "/".to_owned()
    } else {
        encode_path(path)
    };
    Some((host, path))
}

/// The WHATWG path percent-encode set, as `pathname` writes a path.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for character in path.chars() {
        if character.is_ascii()
            && !matches!(
                character,
                ' ' | '"' | '<' | '>' | '`' | '{' | '}' | '^' | '|'
            )
            && !character.is_ascii_control()
        {
            out.push(character);
        } else {
            let mut buffer = [0_u8; 4];
            for byte in character.encode_utf8(&mut buffer).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

fn normalise(host: &str, raw_path: &str) -> Option<(String, String)> {
    let path = raw_path.trim_start_matches('/').trim_end_matches('/');
    let path = match path.len().checked_sub(4) {
        Some(at) if path.is_char_boundary(at) && path[at..].eq_ignore_ascii_case(".git") => {
            &path[..at]
        }
        _ => path,
    };
    if path.is_empty() || !path.contains('/') {
        return None;
    }
    Some((host.to_lowercase(), path.to_owned()))
}

/// `guessForge(host)`: only the two canonical hosts.
pub fn guess_forge(host: &str) -> Option<&'static str> {
    match host.to_lowercase().as_str() {
        "github.com" | "www.github.com" => Some("github"),
        "gitlab.com" | "www.gitlab.com" => Some("gitlab"),
        _ => None,
    }
}

/// `guessForgeFromRemote(repoPath, remote)`: the forge a repository's remote points at.
pub async fn guess_forge_from_remote(repo_path: &str, remote: &str) -> Option<&'static str> {
    let url = remote_url(repo_path, remote).await?;
    guess_forge(&parse_remote_url(&url)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(url: &str) -> Option<(String, String)> {
        parse_remote_url(url)
    }

    #[test]
    fn remotes_are_read_as_the_forge_reads_them() {
        let both = |host: &str, path: &str| Some((host.to_owned(), path.to_owned()));
        assert_eq!(
            parsed("git@github.com:Acme/App.git"),
            both("github.com", "Acme/App")
        );
        assert_eq!(
            parsed("github.com:acme/app"),
            both("github.com", "acme/app")
        );
        assert_eq!(
            parsed("https://GitLab.com/group/sub/repo.git/"),
            both("gitlab.com", "group/sub/repo")
        );
        assert_eq!(
            parsed("ssh://git@host.example:22/team/repo"),
            both("host.example", "team/repo")
        );
        assert_eq!(
            parsed("https://user:pw@github.com/acme/app?x=1#y"),
            both("github.com", "acme/app")
        );
        assert_eq!(parsed("https://github.com/acme"), None);
        assert_eq!(parsed("file:///srv/repo.git"), None);
        assert_eq!(parsed("/srv/repo.git"), None);
        assert_eq!(parsed("  "), None);
        assert_eq!(guess_forge("WWW.GitHub.com"), Some("github"));
        assert_eq!(guess_forge("git.example.com"), None);
    }
}
