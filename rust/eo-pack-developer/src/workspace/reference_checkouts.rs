//! `workspace/referenceCheckouts.ts` (EO-632): a detached checkout of a branch of any repository
//! on an item's project, kept in that repository's git directory (`eo-references/<KEY>/<branch>`),
//! and removed when the item settles or is deleted, saying on it what was written to one.

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::git::{self, GitOptions, code_span};
use super::state::{
    config_text, get_item_by_key, list_git_workspaces, post_note, project_git_workspaces,
};

const REFERENCES_DIRECTORY: &str = "eo-references";
const RECORD_FILE: &str = "eo-reference.json";
const LISTED_PATHS: usize = 10;

/// `ReferenceRepository`.
#[derive(Debug, Clone)]
pub struct ReferenceRepository {
    pub name: String,
    pub repo_path: String,
    pub remote: String,
}

/// `repositoryOf(workspace)`.
fn repository_of(workspace: &Value) -> ReferenceRepository {
    ReferenceRepository {
        name: config_text(workspace, "name"),
        repo_path: config_text(workspace, "repoPath"),
        remote: config_text(workspace, "forgeRemote"),
    }
}

/// `referencesRoot(repoPath)`.
async fn references_root(repo_path: &str) -> Result<String, String> {
    let common = git::run(
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        repo_path,
    )
    .await?;
    Ok(git::join(&[&common, REFERENCES_DIRECTORY]))
}

/// `encodeURIComponent(text)`.
pub fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `decodeURIComponent(text)`, or the text as it is where it does not decode.
pub fn decode_uri_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = text
                .get(at + 1..at + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            let Some(byte) = hex else {
                return text.to_owned();
            };
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// `referencePath(root, itemKey, branch)`.
fn reference_path(root: &str, item_key: &str, branch: &str) -> String {
    git::join(&[root, item_key, &encode_uri_component(branch)])
}

/// `validBranchName(repoPath, branch)`.
async fn valid_branch_name(repo_path: &str, branch: &str) -> bool {
    if branch.is_empty() || branch.starts_with('-') {
        return false;
    }
    git::run(
        &["check-ref-format", &format!("refs/heads/{branch}")],
        repo_path,
    )
    .await
    .is_ok()
}

/// `commitOf(cwd, ref)`.
async fn commit_of(cwd: &str, reference: &str) -> Option<String> {
    git::run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        cwd,
    )
    .await
    .ok()
    .filter(|commit| !commit.is_empty())
}

/// `resolveCommit`: the remote's tip where the remote has the branch, else the local branch.
async fn resolve_commit(
    repository: &ReferenceRepository,
    branch: &str,
    signal: Option<&AbortSignal>,
) -> Result<(String, &'static str), String> {
    let ReferenceRepository {
        name,
        repo_path,
        remote,
    } = repository;
    let network = GitOptions::network(signal);
    if git::run(&["remote", "get-url", remote], repo_path)
        .await
        .is_ok()
    {
        let failed = |error: &str| {
            format!(
                "Could not fetch `{branch}` from {name}'s remote `{remote}`: {}. Nothing was checked out.",
                code_span(error)
            )
        };
        let listed = git::git(
            &[
                "ls-remote",
                "--heads",
                remote,
                &format!("refs/heads/{branch}"),
            ],
            repo_path,
            &network,
        )
        .await
        .map_err(|error| failed(&error))?;
        if !listed.is_empty() {
            let tracking = format!("refs/remotes/{remote}/{branch}");
            git::git(
                &[
                    "fetch",
                    "--no-tags",
                    remote,
                    &format!("+refs/heads/{branch}:{tracking}"),
                ],
                repo_path,
                &network,
            )
            .await
            .map_err(|error| failed(&error))?;
            if let Some(commit) = commit_of(repo_path, &tracking).await {
                return Ok((commit, "remote"));
            }
        }
    }
    if let Some(local) = commit_of(repo_path, &format!("refs/heads/{branch}")).await {
        return Ok((local, "local"));
    }
    Err(format!(
        "{name} has no branch `{branch}`, on its remote `{remote}` or locally. Nothing was checked out."
    ))
}

/// `checkoutReference(repository, itemKey, branch, report)`: the `ReferenceCheckout`, or why
/// none was made.
pub async fn checkout_reference(
    repository: &ReferenceRepository,
    item_key: &str,
    branch: &str,
    report: &dyn Fn(&str),
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    if !valid_branch_name(&repository.repo_path, branch).await {
        return Err(format!(
            "`{branch}` is not a branch name git accepts. Nothing was checked out."
        ));
    }
    let (commit, source) = resolve_commit(repository, branch, signal).await?;
    let root = references_root(&repository.repo_path)
        .await
        .map_err(|error| {
            format!(
                "Could not find {}'s git directory: {}. Nothing was checked out.",
                repository.name,
                code_span(&error)
            )
        })?;
    let path = reference_path(&root, item_key, branch);
    if std::path::Path::new(&path).exists() {
        let _ = remove_reference_checkout(
            &repository.name,
            &repository.repo_path,
            &path,
            branch,
            report,
        )
        .await;
    }
    if let Err(error) = git::run(
        &["worktree", "add", "--detach", &path, &commit],
        &repository.repo_path,
    )
    .await
    {
        let _ = remove_all(&path);
        let _ = git::run(&["worktree", "prune"], &repository.repo_path).await;
        let _ = std::fs::remove_dir(git::join(&[&path, ".."]));
        return Err(format!(
            "Could not check out `{branch}` of {}: {}",
            repository.name,
            code_span(&error)
        ));
    }
    if let Ok(admin) = git::run(&["rev-parse", "--absolute-git-dir"], &path).await {
        let record = json!({ "branch": branch, "commit": commit, "source": source });
        // `writeFile` rejects, and the checkout is made all the same.
        let _ = std::fs::write(git::join(&[&admin, RECORD_FILE]), record.to_string());
    }
    Ok(json!({
        "path": path,
        "commit": commit,
        "source": source,
        "repository": repository.name,
        "branch": branch,
    }))
}

/// `rm(path, { recursive: true, force: true })`.
fn remove_all(path: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(found) if found.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
    }
}

/// `FoundReferenceCheckout`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundReferenceCheckout {
    pub item_key: String,
    pub branch: String,
    pub path: String,
}

/// `directoriesIn(path)`.
fn directories_in(path: &str) -> Vec<String> {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// `listReferenceCheckouts(repoPath, itemKey?)`.
pub async fn list_reference_checkouts(
    repo_path: &str,
    item_key: Option<&str>,
) -> Vec<FoundReferenceCheckout> {
    let Ok(root) = references_root(repo_path).await else {
        return Vec::new();
    };
    let keys = match item_key {
        None => directories_in(&root),
        Some(key) if std::path::Path::new(&git::join(&[&root, key])).exists() => {
            vec![key.to_owned()]
        }
        Some(_) => Vec::new(),
    };
    let mut found = Vec::new();
    for key in keys {
        for encoded in directories_in(&git::join(&[&root, &key])) {
            found.push(FoundReferenceCheckout {
                item_key: key.clone(),
                branch: decode_uri_component(&encoded),
                path: git::join(&[&root, &key, &encoded]),
            });
        }
    }
    found
}

/// `lines(text)`.
fn lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .filter(|line| !line.trim_matches(eo_js::is_js_whitespace).is_empty())
        .collect()
}

/// `count(n, noun)`.
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// `listPaths(paths)`.
fn list_paths(paths: &[&str]) -> String {
    let shown = paths
        .iter()
        .take(LISTED_PATHS)
        .map(|path| format!("`{path}`"))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > LISTED_PATHS {
        format!("{shown} and {} more", paths.len() - LISTED_PATHS)
    } else {
        shown
    }
}

/// `readRecord(path)`: the commit EO checked out, where its record says one.
async fn read_record(path: &str) -> Option<String> {
    let admin = git::run(&["rev-parse", "--absolute-git-dir"], path)
        .await
        .ok()?;
    let text = std::fs::read_to_string(git::join(&[&admin, RECORD_FILE])).ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    parsed.get("commit")?.as_str().map(str::to_owned)
}

/// `inspect(path)`: what was written to a reference checkout.
async fn inspect(path: &str) -> Vec<String> {
    let mut found = Vec::new();
    let tracked = git::run(&["diff", "--name-only", "HEAD"], path).await;
    let untracked = git::run(&["ls-files", "--others", "--exclude-standard"], path).await;
    match (&tracked, &untracked) {
        (Ok(tracked), Ok(untracked)) => {
            let changed = lines(tracked);
            let added = lines(untracked);
            if !changed.is_empty() {
                found.push(format!(
                    "{} changed: {}",
                    count(changed.len(), "tracked file"),
                    list_paths(&changed)
                ));
            }
            if !added.is_empty() {
                found.push(format!(
                    "{} added: {}",
                    count(added.len(), "untracked file"),
                    list_paths(&added)
                ));
            }
        }
        _ => {
            let tracked_error = tracked.as_ref().err().map(|error| code_span(error));
            let untracked_error = untracked.as_ref().err().map(|error| code_span(error));
            found.push(format!(
                "its state could not be read ({}{}{})",
                tracked_error.clone().unwrap_or_default(),
                if tracked_error.is_some() && untracked_error.is_some() {
                    "; "
                } else {
                    ""
                },
                untracked_error.unwrap_or_default()
            ));
        }
    }
    let record = read_record(path).await;
    let head = commit_of(path, "HEAD").await;
    match record {
        None => found.push(
            "EO's record of the commit it checked out is missing, so whether HEAD moved cannot be said"
                .to_owned(),
        ),
        Some(commit) if head.as_deref() != Some(commit.as_str()) => found.push(format!(
            "HEAD moved from {} to {}",
            first_units(&commit, 12),
            head.as_deref()
                .map_or_else(|| "nothing".to_owned(), |head| first_units(head, 12))
        )),
        Some(_) => {}
    }
    found
}

/// `text.slice(0, n)`.
fn first_units(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `removeReferenceCheckout(repository, path, branch, report)`: whether it is gone, and git's
/// error where it is not.
pub async fn remove_reference_checkout(
    name: &str,
    repo_path: &str,
    path: &str,
    branch: &str,
    report: &dyn Fn(&str),
) -> Result<(), Option<String>> {
    let found = inspect(path).await;
    if !found.is_empty() {
        report(&format!(
            "The reference checkout of {name}'s `{branch}` at `{path}` was written to, and EO is removing it anyway — it is a copy for reading, not anyone's work: {}.",
            found.join("; ")
        ));
    }
    let removed = git::run(
        &["worktree", "remove", "--force", "--force", path],
        repo_path,
    )
    .await;
    if removed.is_err() || std::path::Path::new(path).exists() {
        let _ = remove_all(path);
        let _ = git::run(&["worktree", "prune"], repo_path).await;
    }
    let _ = std::fs::remove_dir(git::join(&[path, ".."]));
    if std::path::Path::new(path).exists() {
        Err(removed.err())
    } else {
        Ok(())
    }
}

/// `referenceCheckoutFor(db, item, request)`: `{ ok: true, checkout }` or `{ ok: false, reason }`.
pub async fn reference_checkout_for(
    store: &Store,
    item: &Value,
    repository: &str,
    branch: &str,
    signal: Option<&AbortSignal>,
) -> Outcome<Value> {
    let key = item["key"].as_str().unwrap_or_default();
    let repositories = match item["projectId"].as_str() {
        Some(project) => project_git_workspaces(store, project)?,
        None => Vec::new(),
    };
    let Some(workspace) = repositories
        .iter()
        .find(|candidate| candidate["config"]["name"] == repository)
    else {
        let names: Vec<String> = repositories
            .iter()
            .map(|candidate| config_text(candidate, "name"))
            .collect();
        let reason = if names.is_empty() {
            format!(
                "{key}'s project has no repositories, so there is no `{repository}` to check out."
            )
        } else {
            format!(
                "`{repository}` is not a repository on {key}'s project. Its repositories are: {}.",
                names.join(", ")
            )
        };
        return Ok(json!({ "ok": false, "reason": reason }));
    };
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    let noted = std::cell::RefCell::new(Ok(()));
    let report = |changed: &str| {
        if noted.borrow().is_ok() {
            *noted.borrow_mut() = post_note(store, &item_id, changed);
        }
    };
    let made = checkout_reference(&repository_of(workspace), key, branch, &report, signal).await;
    noted.into_inner()?;
    Ok(match made {
        Ok(checkout) => json!({ "ok": true, "checkout": checkout }),
        Err(reason) => json!({ "ok": false, "reason": reason }),
    })
}

/// `releaseReferenceCheckouts(db, item)`: every reference checkout the item holds, removed.
pub async fn release_reference_checkouts(
    store: &Store,
    item_id: &str,
    item_key: &str,
) -> Outcome<Vec<String>> {
    let mut removed = Vec::new();
    for workspace in list_git_workspaces(store)? {
        let repository = repository_of(&workspace);
        for found in list_reference_checkouts(&repository.repo_path, Some(item_key)).await {
            let noted = std::cell::RefCell::new(Ok(()));
            let report = |changed: &str| {
                if noted.borrow().is_ok() {
                    *noted.borrow_mut() = post_note(store, item_id, changed);
                }
            };
            let outcome = remove_reference_checkout(
                &repository.name,
                &repository.repo_path,
                &found.path,
                &found.branch,
                &report,
            )
            .await;
            noted.into_inner()?;
            match outcome {
                Ok(()) => removed.push(found.path),
                Err(error) => eprintln!(
                    "[eo] could not remove the reference checkout {} for {item_key}: {}",
                    found.path,
                    error.unwrap_or_else(|| "it is still on disk".to_owned())
                ),
            }
        }
    }
    Ok(removed)
}

/// `releaseStaleReferenceCheckouts(db)`: those of items no longer on their way.
pub async fn release_stale_reference_checkouts(store: &Store) -> Outcome<Vec<String>> {
    let mut removed = Vec::new();
    for workspace in list_git_workspaces(store)? {
        let repository = repository_of(&workspace);
        for found in list_reference_checkouts(&repository.repo_path, None).await {
            if super::dispatch_workspace::still_on_its_way(store, &found.item_key)? {
                continue;
            }
            let item = get_item_by_key(store, &found.item_key)?;
            let item_id = item
                .as_ref()
                .and_then(|item| item["id"].as_str())
                .map(str::to_owned);
            let noted = std::cell::RefCell::new(Ok(()));
            let report = |changed: &str| match &item_id {
                Some(id) => {
                    if noted.borrow().is_ok() {
                        *noted.borrow_mut() = post_note(store, id, changed);
                    }
                }
                None => println!("[eo] {changed}"),
            };
            let outcome = remove_reference_checkout(
                &repository.name,
                &repository.repo_path,
                &found.path,
                &found.branch,
                &report,
            )
            .await;
            noted.into_inner()?;
            match outcome {
                Ok(()) => removed.push(found.path),
                Err(error) => eprintln!(
                    "[eo] could not remove the reference checkout {} for {}: {}",
                    found.path,
                    found.item_key,
                    error.unwrap_or_else(|| "it is still on disk".to_owned())
                ),
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_encoded_as_encode_uri_component_encodes_it() {
        assert_eq!(encode_uri_component("eo/KAN-1 x"), "eo%2FKAN-1%20x");
        assert_eq!(decode_uri_component("eo%2FKAN-1%20x"), "eo/KAN-1 x");
        assert_eq!(decode_uri_component("bad%zz"), "bad%zz");
    }
}
