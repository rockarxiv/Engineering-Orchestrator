//! `workspace/sandboxWritable.ts` (EO-934, rust/W8.md P1b): what a sandboxed agent may write in
//! an item's checkout — the worktree, its own git directory, the common git directory's `objects`,
//! `refs` and `logs`, and the repository's extra writable paths — worked out by EO for each turn
//! and never read from the worktree as authority. Every path is judged where it really lands
//! (`whereItLands`, the core's fence's), and never the common git directory itself, its `hooks` or
//! its `config`.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::git;

/// `sandboxWritablePaths(worktree, repoPath, extraWritablePaths)`: the paths, and what was not
/// lent and why, said once.
pub async fn sandbox_writable_paths(
    worktree: &str,
    repo_path: Option<&str>,
    extra_writable_paths: &[String],
) -> (Vec<String>, Option<String>) {
    let Some(checkout) = landing(worktree, None) else {
        return (
            vec![worktree.to_owned()],
            Some(narrowed(&format!(
                "EO could not tell where the checkout {worktree} is"
            ))),
        );
    };
    let (common, own) = match git_directories(&checkout, repo_path).await {
        Ok(found) => found,
        Err(problem) => return (vec![checkout], Some(narrowed(&problem))),
    };

    let mut writable = vec![checkout];
    if let Some(own) = own {
        writable.push(own);
    }
    for name in ["objects", "refs", "logs"] {
        if let Some(path) = landing(&git::join(&[&common, name]), None)
            && !reopens_git(&path, &common)
        {
            writable.push(path);
        }
    }

    let extras: Vec<(String, Option<String>)> = extra_writable_paths
        .iter()
        .map(|extra| {
            let real = if git::is_absolute(extra) {
                landing(extra, None)
            } else {
                None
            };
            (extra.clone(), real)
        })
        .collect();
    let candidates: Vec<String> = extras
        .iter()
        .filter_map(|(_, real)| real.clone())
        .filter(|real| !is_within(real, &common) && !is_within(&common, real))
        .collect();
    let mut dropped: Vec<String> = Vec::new();
    let mut lent: HashSet<String> = HashSet::new();
    for (extra, real) in &extras {
        let inside_another = real.as_ref().is_some_and(|real| {
            writable.iter().any(|root| is_within(real, root))
                || candidates
                    .iter()
                    .any(|other| other != real && is_within(real, other))
        });
        let refused = match real {
            None => true,
            Some(real) => !candidates.contains(real) || inside_another || lent.contains(real),
        };
        if refused {
            if real.as_ref().is_none_or(|real| !lent.contains(real)) {
                dropped.push(extra.clone());
            }
            continue;
        }
        if let Some(real) = real {
            lent.insert(real.clone());
            writable.push(real.clone());
        }
    }
    let mut unique: Vec<String> = Vec::new();
    for path in writable {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    let problem = (!dropped.is_empty()).then(|| {
        format!(
            "EO did not let this sandboxed agent write {}, from the repository's extra writable paths: each is, or leads by a link to, the repository's git directory or something above it, or is inside a path the agent can already write, or could not be followed.",
            dropped
                .iter()
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    });
    (unique, problem)
}

/// `gitDirectories(checkout, repoPath)`: the common git directory from the repository's own
/// checkout, and the worktree's own directory under it, cross-checked against what the
/// worktree's `.git` file and that directory's `commondir` say.
async fn git_directories(
    checkout: &str,
    repo_path: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let Some(repo_path) = repo_path else {
        return Err("this item's repository is not one EO knows".into());
    };
    let asked = git::run(
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        repo_path,
    )
    .await;
    let common = match &asked {
        Ok(path) if !path.is_empty() => landing(path, None),
        _ => None,
    };
    let Some(common) = common else {
        let why = match asked {
            Ok(_) => String::new(),
            Err(error) => format!(" ({error})"),
        };
        return Err(format!(
            "git could not say where {repo_path}'s git directory is{why}"
        ));
    };

    if landing(repo_path, None).as_deref() == Some(checkout) {
        return Ok((common, None));
    }

    let dot_git = git::join(&[checkout, ".git"]);
    let worktrees = git::join(&[&common, "worktrees"]);
    let mut entries: Vec<String> = std::fs::read_dir(&worktrees)
        .map(|listed| {
            listed
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    // `readdir`'s order: by name, as the file system lists it on every platform EO runs on.
    entries.sort();
    let mut naming: Vec<String> = Vec::new();
    for entry in entries {
        let directory = git::join(&[&common, "worktrees", &entry]);
        let Ok(named) = std::fs::read_to_string(git::join(&[&directory, "gitdir"])) else {
            continue;
        };
        if landing(eo_core::ported::js_trim(&named), Some(&directory)).as_deref()
            == Some(dot_git.as_str())
        {
            naming.push(directory);
        }
    }
    if naming.len() != 1 {
        return Err(if naming.is_empty() {
            format!("no worktree of {repo_path} is recorded at {checkout}")
        } else {
            format!("more than one worktree of {repo_path} claims {checkout}")
        });
    }
    let own = landing(naming.first().map_or("", String::as_str), None);
    let Some(own) = own.filter(|own| *own != worktrees && is_within(own, &worktrees)) else {
        return Err(format!(
            "the worktree's git directory under {common} could not be followed"
        ));
    };

    let pointer = std::fs::read_to_string(&dot_git)
        .ok()
        .and_then(|text| gitdir_pointer(&text));
    if pointer
        .and_then(|pointer| landing(&pointer, Some(checkout)))
        .as_deref()
        != Some(own.as_str())
    {
        return Err(format!(
            "the checkout's .git file no longer points at its own git directory under {common}"
        ));
    }
    let commondir = std::fs::read_to_string(git::join(&[&own, "commondir"]))
        .ok()
        .map(|text| eo_core::ported::js_trim(&text).to_owned());
    if commondir
        .and_then(|commondir| landing(&commondir, Some(&own)))
        .as_deref()
        != Some(common.as_str())
    {
        return Err(format!(
            "the checkout's git directory no longer names {common} as its repository"
        ));
    }
    Ok((common, Some(own)))
}

/// `/^gitdir:\s*(.+?)\s*$/m`'s capture.
fn gitdir_pointer(text: &str) -> Option<String> {
    text.split('\n').find_map(|line| {
        let rest = line.strip_prefix("gitdir:")?;
        let rest = rest.trim_start_matches(is_regex_space);
        let rest = rest.trim_end_matches(is_regex_space);
        (!rest.is_empty()).then(|| rest.to_owned())
    })
}

/// JavaScript's `\s`.
fn is_regex_space(character: char) -> bool {
    eo_js::is_js_whitespace(character)
}

/// `landing(path, base)`: where `path` really lands, a relative one from `base`, or none.
fn landing(path: &str, base: Option<&str>) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let absolute = if git::is_absolute(path) {
        path.to_owned()
    } else {
        format!("{}/{path}", base?)
    };
    eo_core::core::providers::call_fence::where_it_lands(&absolute).ok()
}

/// `reopensGit(path, common)`.
fn reopens_git(path: &str, common: &str) -> bool {
    is_within(common, path)
        || is_within(path, &git::join(&[common, "hooks"]))
        || is_within(path, &git::join(&[common, "config"]))
}

/// `isWithin(child, parent)`: `parent` or below it, by whole components.
fn is_within(child: &str, parent: &str) -> bool {
    if child == parent {
        return true;
    }
    let rest = relative(parent, child);
    !rest.is_empty() && !rest.starts_with("..") && !git::is_absolute(&rest)
}

/// `path.relative(from, to)` for two absolute posix paths.
fn relative(from: &str, to: &str) -> String {
    if cfg!(windows) {
        return eo_core::node_path::win32::relative(from, to);
    }
    let from = git::resolve(from);
    let to = git::resolve(to);
    if from == to {
        return String::new();
    }
    let from: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let mut parts: Vec<&str> = vec![".."; from.len() - shared];
    parts.extend(to.iter().skip(shared));
    parts.join("/")
}

/// `narrowed(why)`.
fn narrowed(why: &str) -> String {
    let mut characters = why.chars();
    let first = characters
        .next()
        .map(|first| first.to_uppercase().collect::<String>())
        .unwrap_or_default();
    format!(
        "{first}{}, so this sandboxed agent may write only its checkout, and its commits will fail.",
        characters.as_str()
    )
}

/// `sandboxWritableOption(db, agent, workspace)`: none for an agent that is not sandboxed; else
/// the paths, and the problem where some were not lent.
pub async fn sandbox_writable_option(
    agent: &Value,
    cwd: &str,
    repository: Option<&Value>,
) -> Result<Option<(Vec<String>, Option<String>)>, String> {
    if !core_domain_rs::port::agent_sandboxed(agent.clone())? {
        return Ok(None);
    }
    let repo_path = repository.and_then(|repository| repository["config"]["repoPath"].as_str());
    let extras: Vec<String> = repository
        .and_then(|repository| repository["config"]["extraWritablePaths"].as_array())
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(sandbox_writable_paths(cwd, repo_path, &extras).await))
}

/// The paths and problem as an answer carries them.
pub fn as_answer(paths: &[String], problem: Option<&str>) -> Value {
    json!({ "paths": paths, "problem": problem })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_judged_by_whole_components() {
        assert!(is_within("/a/b", "/a"));
        assert!(is_within("/a", "/a"));
        assert!(!is_within("/ab", "/a"));
        assert!(!is_within("/a", "/a/b"));
        assert_eq!(relative("/a/b", "/a/c/d"), "../c/d");
        assert_eq!(
            gitdir_pointer("gitdir: /r/.git/worktrees/X \n").as_deref(),
            Some("/r/.git/worktrees/X")
        );
        assert_eq!(
            narrowed("no worktree"),
            "No worktree, so this sandboxed agent may write only its checkout, and its commits will fail."
        );
    }
}
