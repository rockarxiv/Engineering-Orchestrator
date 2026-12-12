//! What the developer pack does once as the core boots itself (rust/W8.md P5, B1's
//! `core/boot`), at the points of `startMain` that make the same passes: `checkGitAvailable`
//! (G-01) first, asked and not waited for; and `retireForgeQueue` (`outbox/retireForgeQueue.ts`)
//! before anything sweeps or drains.

use eo_core::core::store::Store;
use serde_json::json;

use crate::answering::{post_comment, read};

/// The outbox channel the old forge queue held pull requests in.
const FORGE_CHANNEL: &str = "forge";

/// `ONE_YEAR_MS`: how far past now `duePushes` is asked, so every row reads as due.
const ONE_YEAR_MS: i64 = 365 * 24 * 60 * 60 * 1000;

/// A row the old forge queue was still holding: its id and its item's.
struct Stranded {
    id: String,
    item_id: String,
}

/// `retireForgeQueue(db)`: every pull request the old forge queue still holds, removed, each with
/// an escalation on its item saying nothing was lost and how to open it. How many it retired.
pub fn retire_forge_queue(store: &Store) -> Result<usize, String> {
    let now = store.now();
    let stranded = read(store, |connection| {
        // `duePushes(db, "forge", now + ONE_YEAR_MS, Number.MAX_SAFE_INTEGER)`.
        let mut statement = connection
            .prepare(
                "SELECT id, item_id FROM outbox WHERE (channel = ?1 AND next_attempt_at <= ?2) ORDER BY id ASC LIMIT ?3",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                rusqlite::params![FORGE_CHANNEL, now + ONE_YEAR_MS, 9_007_199_254_740_991_i64],
                |row| {
                    Ok(Stranded {
                        id: row.get(0)?,
                        item_id: row.get(1)?,
                    })
                },
            )
            .map_err(|error| error.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| error.to_string())
    })?;
    for entry in &stranded {
        // `completePush(db, entry.id)`.
        store
            .write(|transaction| {
                transaction.execute("DELETE FROM outbox WHERE id = ?1", [&entry.id])?;
                Ok(())
            })
            .map_err(|thrown| thrown.0)?;
        let (key, branch) = read(store, |connection| {
            let item = eo_core::core::store::items::get_item(connection, &entry.item_id)
                .map_err(|error| error.to_string())?;
            let Some(item) = item else {
                return Ok((None, None));
            };
            let git = eo_core::ported::registry::read_git_state(
                eo_core::ported::registry::git_extension(connection, &entry.item_id)?.as_ref(),
            );
            Ok((item["key"].as_str().map(str::to_owned), git.branch))
        })?;
        let named = match &branch {
            None => "The branch ".to_owned(),
            Some(branch) => format!("`{branch}` "),
        };
        post_comment(
            store,
            &json!({
                "itemId": entry.item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "body": format!(
                    "EO had a pull request queued for {} when it last shut down, and the queue it was waiting in no longer exists — \
            pull requests are opened by the merge step itself now, which is what lets it tell you when one fails.\n\n\
            Nothing was lost: the branch and its commits are untouched. {named}simply has no pull request open. Move this ticket through the merge step again to open one.",
                    key.as_deref().unwrap_or("this item")
                ),
                "mentions": [{ "type": "human" }],
            }),
        )?;
    }
    Ok(stranded.len())
}

/// `git --version` in the process's directory, as `git(args, cwd)` runs it: its trimmed output,
/// or the error `extractGitError` reads.
fn git_version() -> Result<String, String> {
    let mut command = std::process::Command::new("git");
    // `composeGitArgs`: Windows' long paths.
    if cfg!(windows) {
        command.args(["-c", "core.longpaths=true"]);
    }
    let output = command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => "spawn git ENOENT".to_owned(),
            _ => error.to_string(),
        })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(if stderr.is_empty() {
        "Command failed: git --version".to_owned()
    } else {
        stderr
    })
}

/// `checkGitAvailable()` with `startMain`'s line: on a thread of its own, not waited for.
pub fn check_git_available() {
    let spawned = std::thread::Builder::new()
        .name("eo-git-check".into())
        .spawn(|| match git_version() {
            Ok(version) => eprintln!("[eo] {version}"),
            Err(error) => eprintln!(
                "[eo] git is not available on PATH — EO needs it for worktrees. ({error})"
            ),
        });
    if let Err(error) = spawned {
        eprintln!("[eo] could not check for git: {error}");
    }
}

/// `retireForgeQueue` with `startMain`'s line.
pub fn retire_forge_queue_logged(store: &Store) {
    match retire_forge_queue(store) {
        Ok(0) => {}
        Ok(retired) => {
            eprintln!(
                "[eo] retired {retired} pull request(s) the old forge queue was still holding"
            );
        }
        Err(error) => eprintln!("[eo] could not retire the old forge queue: {error}"),
    }
}
