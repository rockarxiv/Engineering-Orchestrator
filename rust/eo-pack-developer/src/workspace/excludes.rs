//! `workspace/excludes.ts`: EO's own directories kept out of `git status` through the checkout's
//! `info/exclude` (EO-413), which is untracked and in nobody's diff.

use super::git;

/// `EO_EXCLUDE_BANNER`.
pub const EO_EXCLUDE_BANNER: &str =
    "# Added by EO for the directories it generates inside a checkout. Safe to delete.";

/// `patternFor(directory)`: anchored at the root, and a directory.
fn pattern_for(directory: &str) -> String {
    let trailing = if directory.ends_with('/') {
        directory.to_owned()
    } else {
        format!("{directory}/")
    };
    if trailing.starts_with('/') {
        trailing
    } else {
        format!("/{trailing}")
    }
}

/// `excludeGeneratedDirectories(worktreePath, directories)`: the patterns it added and the file
/// they went into, or why none could be.
pub async fn exclude_generated_directories(
    worktree_path: &str,
    directories: &[&str],
) -> Result<(Vec<String>, String), String> {
    let found = git::run(&["rev-parse", "--git-path", "info/exclude"], worktree_path).await?;
    let raw = eo_core::ported::js_trim(&found);
    if raw.is_empty() {
        return Err("git did not say where info/exclude is.".to_owned());
    }
    let file = if git::is_absolute(raw) {
        raw.to_owned()
    } else {
        git::join(&[worktree_path, raw])
    };
    let current = std::fs::read(&file)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let present: std::collections::HashSet<&str> = current
        .split('\n')
        .map(|line| line.trim_matches(eo_js::is_js_whitespace))
        .collect();
    let missing: Vec<String> = directories
        .iter()
        .map(|directory| pattern_for(directory))
        .filter(|pattern| !present.contains(pattern.as_str()))
        .collect();
    if missing.is_empty() {
        return Ok((Vec::new(), file));
    }
    let head = if current.is_empty() || current.ends_with('\n') {
        current.clone()
    } else {
        format!("{current}\n")
    };
    let banner = if current.contains(EO_EXCLUDE_BANNER) {
        String::new()
    } else {
        format!("{EO_EXCLUDE_BANNER}\n")
    };
    let parent = git::dirname(&file);
    if let Err(error) = std::fs::create_dir_all(&parent) {
        return Err(git::node_fs_message(&error, "mkdir", &parent));
    }
    if let Err(error) = std::fs::write(&file, format!("{head}{banner}{}\n", missing.join("\n"))) {
        return Err(git::node_fs_message(&error, "open", &file));
    }
    Ok((missing, file))
}
