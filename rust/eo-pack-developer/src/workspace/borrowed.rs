//! `workspace/borrowed.ts` (KAN-27): the files an item's branch added that are byte-identical to
//! one in a sibling's checkout, where the sibling had it first. What the implementation's check
//! reports is P1b's; how to look is here.

use std::collections::{BTreeMap, HashMap, HashSet};

use sha2::{Digest, Sha256};

use super::git;
use super::worktrees::{
    REPOSITORY_INDEX_DIRECTORIES, default_worktree_root, is_repository_index_path,
};

/// `SKIP`.
const SKIP: [&str; 10] = [
    ".git",
    "node_modules",
    "dist",
    "build",
    "out",
    "target",
    "vendor-cache",
    ".next",
    ".turbo",
    REPOSITORY_INDEX_DIRECTORIES[0],
];
/// `MAX_FILES_SCANNED`.
const MAX_FILES_SCANNED: i64 = 4000;

/// `BorrowedFile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorrowedFile {
    pub path: String,
    pub from_item_key: String,
}

fn digest(contents: &[u8]) -> String {
    Sha256::digest(contents)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `firstSeenAt(worktreePath, path)`: when the file was first committed, in seconds.
async fn first_seen_at(worktree_path: &str, path: &str) -> Option<i64> {
    let log = git::run(
        &["log", "--diff-filter=A", "--format=%ct", "-1", "--", path],
        worktree_path,
    )
    .await
    .ok()?;
    let first = log.trim().split('\n').next().unwrap_or_default();
    let digits: String = first
        .trim_start()
        .chars()
        .enumerate()
        .take_while(|(at, ch)| ch.is_ascii_digit() || (*at == 0 && (*ch == '-' || *ch == '+')))
        .map(|(_, ch)| ch)
        .collect();
    digits.parse().ok()
}

/// `addedFiles(worktreePath, baseBranch)`.
async fn added_files(worktree_path: &str, base_branch: &str) -> Vec<String> {
    let Ok(diff) = git::run(
        &[
            "diff",
            "--diff-filter=A",
            "--name-only",
            &format!("{base_branch}...HEAD"),
        ],
        worktree_path,
    )
    .await
    else {
        return Vec::new();
    };
    diff.split('\n')
        .filter(|line| {
            !line.trim_matches(eo_js::is_js_whitespace).is_empty()
                && !is_repository_index_path(line)
        })
        .map(str::to_owned)
        .collect()
}

/// `matchingHashes(root, wantedSizes, budget)`: hash → path under `root`, of files of a wanted size.
fn matching_hashes(root: &str, wanted: &HashSet<u64>, budget: &mut i64) -> HashMap<String, String> {
    let mut found = HashMap::new();
    walk(root, root, wanted, budget, &mut found);
    found
}

fn walk(
    root: &str,
    directory: &str,
    wanted: &HashSet<u64>,
    budget: &mut i64,
    found: &mut HashMap<String, String>,
) {
    if *budget <= 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if *budget <= 0 {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let full = git::join(&[directory, &name]);
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(root, &full, wanted, budget, found);
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        *budget -= 1;
        let Ok(info) = std::fs::metadata(&full) else {
            continue;
        };
        if !wanted.contains(&info.len()) {
            continue;
        }
        if let Ok(contents) = std::fs::read(&full) {
            let relative = full
                .strip_prefix(root)
                .map_or(full.as_str(), |rest| rest.trim_start_matches('/'))
                .to_owned();
            found.insert(digest(&contents), relative);
        }
    }
}

/// `borrowedFromSiblings({ worktreePath, itemKey, baseBranch, worktreeRoot })`.
pub async fn borrowed_from_siblings(
    worktree_path: &str,
    item_key: &str,
    base_branch: &str,
    worktree_root: Option<&str>,
) -> Vec<BorrowedFile> {
    let root = worktree_root
        .map(str::to_owned)
        .unwrap_or_else(default_worktree_root);
    let added = added_files(worktree_path, base_branch).await;
    if added.is_empty() {
        return Vec::new();
    }
    // By size, in the order the sizes were first seen, as a `Map` iterates.
    let mut order: Vec<u64> = Vec::new();
    let mut by_size: BTreeMap<usize, (u64, Vec<(String, String)>)> = BTreeMap::new();
    for path in added {
        let Ok(contents) = std::fs::read(git::join(&[worktree_path, &path])) else {
            continue;
        };
        let size = contents.len() as u64;
        if !order.contains(&size) {
            order.push(size);
        }
        let slot = order
            .iter()
            .position(|seen| *seen == size)
            .unwrap_or_default();
        by_size
            .entry(slot)
            .or_insert_with(|| (size, Vec::new()))
            .1
            .push((path, digest(&contents)));
    }
    if by_size.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let siblings: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != item_key)
        .collect();
    let wanted: HashSet<u64> = order.iter().copied().collect();
    let mut borrowed: Vec<BorrowedFile> = Vec::new();
    let mut budget = MAX_FILES_SCANNED;
    for sibling in siblings {
        let sibling_root = git::join(&[&root, &sibling]);
        let hashes = matching_hashes(&sibling_root, &wanted, &mut budget);
        if hashes.is_empty() {
            continue;
        }
        for (_, candidates) in by_size.values() {
            for (path, hash) in candidates {
                let Some(theirs) = hashes.get(hash) else {
                    continue;
                };
                if borrowed.iter().any(|entry| &entry.path == path) {
                    continue;
                }
                let mine = first_seen_at(worktree_path, path).await;
                let their_time = first_seen_at(&sibling_root, theirs).await;
                match (mine, their_time) {
                    (Some(mine), Some(theirs)) if theirs < mine => borrowed.push(BorrowedFile {
                        path: path.clone(),
                        from_item_key: sibling.clone(),
                    }),
                    _ => {}
                }
            }
        }
    }
    borrowed
}
