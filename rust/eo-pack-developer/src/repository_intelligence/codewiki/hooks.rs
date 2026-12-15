//! `codewiki/hooks.ts` (EO-147): CodeWiki's git hooks pointed somewhere disposable, and the
//! repository checked afterwards to see that they went there.
//!
//! The indexer installs `post-commit`, `post-merge` and `post-checkout` hooks where git says a
//! repository's hooks live. EO redirects that answer for the indexer's own process
//! (`GIT_CONFIG_*`, which adds to whatever the environment already declares and never writes a
//! config file), then looks at the repository's real hooks directory: a hook carrying the
//! indexer's marker that was not there before is put back as it was, and reported, so a build
//! that wrote into somebody's repository is never recorded as one that worked.

use std::collections::BTreeMap;

use crate::workspace::git::{self, code_span};

/// `CODEWIKI_HOOK_MARKER`.
pub const HOOK_MARKER: &str = "# >>> codewiki sync hook >>>";

/// `hookRedirectEnv(hooksPath, inherited)`: one more `GIT_CONFIG_*` entry after those the
/// environment already declares.
pub fn hook_redirect_env(hooks_path: &str, declared: Option<&str>) -> Vec<(String, String)> {
    // `Number.parseInt(value, 10)`: the leading integer, if there is one.
    let next = declared
        .map(|text| text.trim_start_matches(eo_core::ported::is_js_space))
        .and_then(|text| {
            let (sign, digits) = match text.strip_prefix('-') {
                Some(rest) => (-1i64, rest),
                None => (1, text.strip_prefix('+').unwrap_or(text)),
            };
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            digits
                .get(..end)
                .filter(|run| !run.is_empty())
                .and_then(|run| run.parse::<i64>().ok())
                .map(|number| sign * number)
        })
        .filter(|declared| *declared > 0)
        .unwrap_or(0);
    vec![
        ("GIT_CONFIG_COUNT".to_owned(), (next + 1).to_string()),
        (
            format!("GIT_CONFIG_KEY_{next}"),
            "core.hooksPath".to_owned(),
        ),
        (format!("GIT_CONFIG_VALUE_{next}"), hooks_path.to_owned()),
    ]
}

/// `HookContainmentOutcome`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub restored: Vec<String>,
    pub leaked: Vec<String>,
}

/// `HookContainment`: the environment to run the indexer with, and what to check afterwards.
pub struct Containment {
    pub env: Vec<(String, String)>,
    decoy_path: Option<String>,
    hooks_path: Option<String>,
    before: BTreeMap<String, Vec<u8>>,
}

/// `repositoryHooksPath(workspacePath)`: where git says this checkout's hooks live.
async fn repository_hooks_path(workspace_path: &str) -> Option<String> {
    let resolved = git::run(&["rev-parse", "--git-path", "hooks"], workspace_path)
        .await
        .ok()
        .filter(|path| !path.is_empty())?;
    // Absolute as this platform reads it: git answers `C:/...` on Windows.
    Some(if git::is_absolute(&resolved) {
        resolved
    } else {
        git::join(&[workspace_path, &resolved])
    })
}

/// `readDirectoryFiles(path)`: every plain file directly in a directory, by name.
fn read_directory_files(path: Option<&str>) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let Some(path) = path else {
        return files;
    };
    let Ok(entries) = std::fs::read_dir(path) else {
        return files;
    };
    for entry in entries.filter_map(Result::ok) {
        let file = entry.path();
        // `statSync`, which follows a link.
        if !std::fs::metadata(&file).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        if let Ok(contents) = std::fs::read(&file) {
            files.insert(entry.file_name().to_string_lossy().into_owned(), contents);
        }
    }
    files
}

/// `markedHooks(path)`: the files carrying the indexer's marker, by name, in `readdir`'s order.
fn marked_hooks(path: Option<&str>) -> Vec<String> {
    read_directory_files(path)
        .into_iter()
        .filter(|(_, contents)| String::from_utf8_lossy(contents).contains(HOOK_MARKER))
        .map(|(name, _)| name)
        .collect()
}

/// `containHooks(workspacePath)`.
pub async fn contain_hooks(workspace_path: &str) -> Containment {
    // A decoy EO could not make leaves the hooks where git puts them, and the check below is
    // then the whole of the containment, as it is for a version that ignores the redirect.
    let decoy_path = git::make_temp_directory("eo-codewiki-hooks-").ok();
    let hooks_path = repository_hooks_path(workspace_path).await;
    let before = read_directory_files(hooks_path.as_deref());
    let declared = std::env::var("GIT_CONFIG_COUNT").ok();
    Containment {
        env: decoy_path
            .as_deref()
            .map(|decoy| hook_redirect_env(decoy, declared.as_deref()))
            .unwrap_or_default(),
        decoy_path,
        hooks_path,
        before,
    }
}

impl Containment {
    /// `release()`: every marked hook put back as it was, the decoy removed, and what was found.
    pub fn release(self) -> Outcome {
        let remove_decoy = |decoy: &Option<String>| {
            if let Some(decoy) = decoy {
                let _ = std::fs::remove_dir_all(decoy);
            }
        };
        let Some(hooks_path) = self.hooks_path.as_deref() else {
            remove_decoy(&self.decoy_path);
            return Outcome::default();
        };
        let touched = marked_hooks(Some(hooks_path));
        for name in &touched {
            let file = git::join(&[hooks_path, name]);
            // Left where it is if it cannot be put back: the second look below reports it.
            let _ = match self.before.get(name) {
                None => std::fs::remove_file(&file),
                Some(original) => std::fs::write(&file, original),
            };
        }
        let leaked = marked_hooks(Some(hooks_path));
        remove_decoy(&self.decoy_path);
        Outcome {
            restored: touched
                .iter()
                .filter(|name| !leaked.contains(name))
                .map(|name| git::join(&[hooks_path, name]))
                .collect(),
            leaked: leaked
                .iter()
                .map(|name| git::join(&[hooks_path, name]))
                .collect(),
        }
    }
}

/// `describeHookEscape(outcome)`: the sentence for a build whose hooks reached the repository,
/// or none.
pub fn describe_hook_escape(outcome: &Outcome) -> Option<String> {
    let listed = |paths: &[String]| {
        paths
            .iter()
            .map(|path| code_span(path))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !outcome.leaked.is_empty() {
        return Some(format!(
            "CodeWiki installed git hooks into this repository at {} and EO could not remove them. Remove the block marked \"{HOOK_MARKER}\" from those files.",
            listed(&outcome.leaked)
        ));
    }
    if !outcome.restored.is_empty() {
        return Some(format!(
            "CodeWiki installed git hooks into this repository at {} despite being pointed elsewhere. EO put those files back as they were and stopped, rather than indexing a repository it had just written to.",
            listed(&outcome.restored)
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_redirect_is_added_after_what_is_declared() {
        assert_eq!(
            hook_redirect_env("/tmp/decoy", None),
            vec![
                ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
                ("GIT_CONFIG_KEY_0".to_owned(), "core.hooksPath".to_owned()),
                ("GIT_CONFIG_VALUE_0".to_owned(), "/tmp/decoy".to_owned()),
            ]
        );
        assert_eq!(
            hook_redirect_env("/d", Some("2")).first(),
            Some(&("GIT_CONFIG_COUNT".to_owned(), "3".to_owned()))
        );
        assert_eq!(
            hook_redirect_env("/d", Some("-1")).first(),
            Some(&("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()))
        );
        assert_eq!(
            hook_redirect_env("/d", Some("nonsense")).first(),
            Some(&("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()))
        );
    }
}
