//! `forge/template.ts`: the repository's pull or merge request template, read out of the base
//! branch rather than off disk (F-06), since `gh pr create --body` and `glab mr create
//! --description` both override it.

use crate::workspace::git;

/// `MAX_TEMPLATE_CHARS`.
pub const MAX_TEMPLATE_CHARS: usize = 4_000;

/// `GITHUB_FILES`, in GitHub's documented order.
const GITHUB_FILES: [&str; 6] = [
    ".github/PULL_REQUEST_TEMPLATE.md",
    ".github/pull_request_template.md",
    "PULL_REQUEST_TEMPLATE.md",
    "pull_request_template.md",
    "docs/PULL_REQUEST_TEMPLATE.md",
    "docs/pull_request_template.md",
];

const GITHUB_DIR: &str = ".github/PULL_REQUEST_TEMPLATE";
const GITLAB_DIR: &str = ".gitlab/merge_request_templates";

/// `TemplateLookup`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateLookup {
    pub body: Option<String>,
    pub path: Option<String>,
    /// Several found and none the default: EO uses none and names what it saw.
    pub ambiguous: Option<Vec<String>>,
    pub truncated: bool,
}

/// `findTemplate({ reader: treeReader(repoPath), ref, forge, override })`.
pub async fn find_template(
    repo_path: &str,
    reference: &str,
    forge: &str,
    override_path: Option<&str>,
) -> TemplateLookup {
    if let Some(path) = override_path.filter(|path| !path.is_empty()) {
        return read(repo_path, reference, path).await;
    }
    if forge == "github" {
        for candidate in GITHUB_FILES {
            let found = read(repo_path, reference, candidate).await;
            if found.body.is_some() {
                return found;
            }
        }
        return from_directory(repo_path, reference, GITHUB_DIR, None).await;
    }
    from_directory(repo_path, reference, GITLAB_DIR, Some("default.md")).await
}

/// `treeReader(repoPath).listTree(ref, path)`.
async fn list_tree(repo_path: &str, reference: &str, path: &str) -> Vec<String> {
    match git::list_tree(repo_path, reference, path).await {
        Ok(listed) if !listed.is_empty() => listed
            .split('\n')
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// `fromDirectory(reader, ref, dir, { defaultName })`.
async fn from_directory(
    repo_path: &str,
    reference: &str,
    dir: &str,
    default_name: Option<&str>,
) -> TemplateLookup {
    let entries: Vec<String> = list_tree(repo_path, reference, dir)
        .await
        .into_iter()
        .filter(|path| path.to_lowercase().ends_with(".md"))
        .collect();
    if entries.is_empty() {
        return TemplateLookup::default();
    }
    if let Some(default_name) = default_name
        && let Some(preferred) = entries
            .iter()
            .find(|path| basename(path).to_lowercase() == default_name)
    {
        return read(repo_path, reference, preferred).await;
    }
    if entries.len() == 1 {
        return read(repo_path, reference, &entries[0]).await;
    }
    TemplateLookup {
        ambiguous: Some(entries),
        ..TemplateLookup::default()
    }
}

/// `read(reader, ref, path)`.
async fn read(repo_path: &str, reference: &str, path: &str) -> TemplateLookup {
    let Ok(body) = git::show_file(repo_path, reference, path).await else {
        return TemplateLookup::default();
    };
    if eo_core::ported::js_trim(&body).is_empty() {
        return TemplateLookup::default();
    }
    let units: Vec<u16> = body.encode_utf16().collect();
    let truncated = units.len() > MAX_TEMPLATE_CHARS;
    let body = if truncated {
        format!(
            "{}\n\n_(template truncated by EO)_",
            String::from_utf16_lossy(&units[..MAX_TEMPLATE_CHARS])
        )
    } else {
        body
    };
    TemplateLookup {
        body: Some(body),
        path: Some(path.to_owned()),
        ambiguous: None,
        truncated,
    }
}

/// `path.slice(path.lastIndexOf("/") + 1)`.
fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
