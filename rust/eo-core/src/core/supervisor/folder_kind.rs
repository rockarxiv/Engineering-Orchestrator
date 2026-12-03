//! `folderKind.ts`: a directory somebody already has, as a workspace kind (EO-299) — the folder
//! or the item's own drawer in it, checked again at every preparation, verified by what the step
//! declares it produces having changed while the run worked, and never released.
//!
//! Also here, because `folder` is the first of the kinds that reads them, the synchronous half of
//! `workspaceFiles.ts` (`resolveWithin`, `fileArtifacts`, `mediaTypeFor`,
//! `FILESYSTEM_CLOCK_GRACE_MS`), `workspacesRepo.ts`'s `folderPathProblem` and `asFolderWorkspace`,
//! and Node's `path.join` and an `fs` error's message, which the kinds' refusals quote.
//! `filesUnder` walks a directory asynchronously and sorts by `localeCompare`, and is asked
//! through [`Deps`]; so are `workspaceFor` (S1's `workspaceResolution`) and `getStep`.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::builtins::{ANY_ACTION, ReleaseRequest, WorkspaceKind, prepared, refused};
use crate::core::store::{Outcome, Thrown, runs};
use crate::core::unported::{Deps, is_undefined};

/// The `folder` kind's slug (`FOLDER_KIND`).
pub const FOLDER_KIND: &str = "folder";

/// How far a file's recorded time may lag the clock EO reads (EO-299).
pub const FILESYSTEM_CLOCK_GRACE_MS: f64 = 2_000.0;

/// The path separator, as Node's `path.sep`.
pub const SEP: char = std::path::MAIN_SEPARATOR;

fn is_separator(c: char) -> bool {
    c == '/' || c == SEP
}

/// Node's `path.normalize` for an absolute or relative path: `.` and `..` resolved lexically,
/// repeated separators folded.
fn normalize(path: &str) -> String {
    let absolute = path.starts_with(is_separator);
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(is_separator) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join(&SEP.to_string());
    match (absolute, joined.is_empty()) {
        (true, _) => format!("{SEP}{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

/// Node's `path.join(a, b)`.
pub fn join(a: &str, b: &str) -> String {
    normalize(&format!("{a}{SEP}{b}"))
}

/// `resolveWithin(root, relativePath)`: where a declared path lands, or `None` outside `root`.
pub fn resolve_within(root: &str, relative_path: &str) -> Option<String> {
    let base = normalize(root);
    let target = if relative_path.starts_with(is_separator) {
        normalize(relative_path)
    } else {
        normalize(&format!("{base}{SEP}{relative_path}"))
    };
    (target == base || target.starts_with(&format!("{base}{SEP}"))).then_some(target)
}

/// Node's `path.extname`.
fn extname(name: &str) -> &str {
    let base = name.rsplit(is_separator).next().unwrap_or(name);
    match base.rfind('.') {
        Some(0) | None => "",
        Some(at) => &base[at..],
    }
}

/// `mediaTypeFor(name)`: by extension, never sniffed.
pub fn media_type_for(name: &str) -> &'static str {
    match extname(name).to_lowercase().as_str() {
        ".txt" | ".log" => "text/plain",
        ".md" => "text/markdown",
        ".csv" => "text/csv",
        ".json" => "application/json",
        ".html" => "text/html",
        ".xml" => "application/xml",
        ".yaml" | ".yml" => "application/yaml",
        ".pdf" => "application/pdf",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".svg" => "image/svg+xml",
        ".webp" => "image/webp",
        ".doc" => "application/msword",
        ".docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ".xls" => "application/vnd.ms-excel",
        ".xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ".ppt" => "application/vnd.ms-powerpoint",
        ".pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ".zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// `filesUnder(root, { since })` (EO-299): every file under a directory, optionally only those
/// touched since a moment, as `WorkspaceFile`s sorted by `localeCompare` on the relative path.
/// A symbolic link is neither followed nor listed; a directory or file that cannot be read is
/// skipped. Synchronous here: the core's kinds answer synchronously (S10b; it was the one name
/// the folder and scratch kinds asked that nothing answered).
pub fn files_under(root: &str, since: Option<f64>) -> Value {
    fn walk(root: &str, directory: &str, since: Option<f64>, found: &mut Vec<(String, Value)>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let absolute = join(directory, &name);
            if kind.is_dir() {
                walk(root, &absolute, since, found);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(stats) = std::fs::metadata(&absolute) else {
                continue;
            };
            let modified = stats
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0.0, |at| at.as_secs_f64() * 1000.0);
            if let Some(since) = since
                && modified < since - FILESYSTEM_CLOCK_GRACE_MS
            {
                continue;
            }
            let base = normalize(root);
            let relative = absolute
                .strip_prefix(&format!("{base}{SEP}"))
                .unwrap_or(&absolute)
                .split(SEP)
                .collect::<Vec<_>>()
                .join("/");
            found.push((
                relative.clone(),
                json!({
                    "relativePath": relative,
                    "absolutePath": absolute,
                    // A JavaScript number: whole milliseconds are an integer there.
                    "modifiedAt": if modified.fract() == 0.0 { json!(modified as i64) } else { json!(modified) },
                    "sizeBytes": stats.len(),
                }),
            ));
        }
    }
    let mut found = Vec::new();
    walk(root, root, since, &mut found);
    found.sort_by(|(a, _), (b, _)| crate::core::providers::paths::locale_compare(a, b));
    Value::Array(found.into_iter().map(|(_, file)| file).collect())
}

/// `fileArtifacts(files)`: `WorkspaceFile`s as the artifacts a run produced.
pub fn file_artifacts(files: &Value) -> Value {
    Value::Array(
        files
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|file| {
                let name = file["relativePath"].as_str().unwrap_or_default();
                json!({
                    "kind": "file",
                    "name": name,
                    "mediaType": media_type_for(name),
                    "path": file["absolutePath"],
                })
            })
            .collect(),
    )
}

/// An `fs` call's error as Node words it: `CODE: description, syscall 'path'`.
pub fn node_fs_message(error: &std::io::Error, syscall: &str, path: &str) -> String {
    use std::io::ErrorKind;
    let (code, description) = match error.kind() {
        ErrorKind::AlreadyExists => ("EEXIST", "file already exists"),
        ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        ErrorKind::ReadOnlyFilesystem => ("EROFS", "read-only file system"),
        _ => return format!("{error}, {syscall} '{path}'"),
    };
    format!("{code}: {description}, {syscall} '{path}'")
}

/// `mkdirSync(path, { recursive: true })`, failing with Node's words.
pub fn mkdir_recursive(path: &str) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|error| node_fs_message(&error, "mkdir", path))
}

/// `codeSpan(text)`, the gated port's.
pub fn code_span(text: &str) -> Outcome<String> {
    desktop_codespan_rs::port::code_span(text.to_owned()).map_err(Thrown)
}

/// `folderPathProblem(path)`: what is wrong with a folder workspace's path, or `None`.
pub fn folder_path_problem(path: &str) -> Option<String> {
    if path.trim_matches(eo_js::is_js_whitespace).is_empty() {
        return Some("A folder workspace needs a path, and this one is empty.".into());
    }
    match std::fs::metadata(path) {
        Ok(stats) if stats.is_dir() => None,
        Ok(_) => Some(format!(
            "{path} is not a directory, so it cannot be a folder workspace."
        )),
        Err(_) => Some(format!(
            "{path} does not exist, so it cannot be a folder workspace. EO does not create it: a path that is not there is usually a typo, and a folder made to match one is a folder nobody will look in."
        )),
    }
}

/// `asFolderWorkspace(workspace)`.
pub fn as_folder_workspace(workspace: &Value) -> Option<&Value> {
    (workspace.get("kind").and_then(Value::as_str) == Some(FOLDER_KIND)).then_some(workspace)
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|found| !found.is_null() && !is_undefined(found))
}

/// `workspaceFor(db, item)`, asked.
pub fn workspace_for(deps: Deps<'_>, item: &Value) -> Outcome<Option<Value>> {
    deps.find("workspaceFor", vec![item.clone()])
}

/// `declaredOutputs(inputs)`, the gated port's.
pub fn declared_outputs(inputs: Option<&Value>) -> Outcome<Vec<String>> {
    let inputs = inputs.filter(|inputs| !is_undefined(inputs)).cloned();
    Ok(core_schemas_workspaces_rs::port::declared_outputs(inputs)
        .map_err(Thrown)?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|output| output.as_str().map(str::to_owned))
        .collect())
}

/// A file's `mtimeMs`.
fn modified_ms(path: &str) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_secs_f64() * 1000.0)
}

fn key_of(item: &Value) -> &str {
    item.get("key").and_then(Value::as_str).unwrap_or_default()
}

/// `folderWorkspaceKind({ db })`.
#[derive(Clone, Copy, Default)]
pub struct FolderKind;

impl FolderKind {
    fn check(key: String, passed: bool, describes: String) -> Value {
        let mut check = Map::new();
        check.insert("key".into(), Value::String(key));
        check.insert("passed".into(), Value::Bool(passed));
        check.insert("blocks".into(), Value::Bool(true));
        check.insert("describes".into(), Value::String(describes));
        Value::Object(check)
    }

    fn verify_outputs(deps: Deps<'_>, item: &Value, run: &Value) -> Outcome<Value> {
        let run_id = run.get("id").and_then(Value::as_str).unwrap_or_default();
        let row = runs::get_run(deps.store, run_id)?;
        let step_id = row
            .as_ref()
            .and_then(|row| present(row.get("stepId")))
            .or_else(|| item.get("stepId"))
            .cloned();
        let step = match step_id {
            Some(Value::Null) | None => None,
            Some(step_id) if is_undefined(&step_id) => None,
            Some(step_id) => deps.find("getStep", vec![step_id])?,
        };
        let outputs = declared_outputs(step.as_ref().and_then(|step| step.get("inputs")))?;
        if outputs.is_empty() {
            return Ok(json!([]));
        }
        let started_at = row
            .as_ref()
            .and_then(|row| present(row.get("startedAt")))
            .and_then(Value::as_f64);
        let cwd = run["workspace"]["cwd"].as_str().unwrap_or_default();
        let mut checks = Vec::new();
        for declared in outputs {
            let key = format!("output:{declared}");
            let Some(target) = resolve_within(cwd, &declared) else {
                checks.push(Self::check(
                    key,
                    false,
                    format!(
                        "This step says it produces {}, which is outside {}. An output is something the run wrote where it worked, so EO will not go looking for it elsewhere.",
                        code_span(&declared)?,
                        code_span(cwd)?
                    ),
                ));
                continue;
            };
            let Some(modified_at) = modified_ms(&target) else {
                checks.push(Self::check(
                    key,
                    false,
                    format!(
                        "This step says it produces {}, and there is no such file in {}.",
                        code_span(&declared)?,
                        code_span(cwd)?
                    ),
                ));
                continue;
            };
            if let Some(started_at) = started_at
                && modified_at < started_at - FILESYSTEM_CLOCK_GRACE_MS
            {
                checks.push(Self::check(
                    key,
                    false,
                    format!(
                        "{} is in {}, but it has not changed since this run started — so what is there is whatever was there before, not what this run produced.",
                        code_span(&declared)?,
                        code_span(cwd)?
                    ),
                ));
                continue;
            }
            checks.push(Self::check(
                key,
                true,
                format!(
                    "{} is in {} and was written while this run was working.",
                    code_span(&declared)?,
                    code_span(cwd)?
                ),
            ));
        }
        Ok(Value::Array(checks))
    }
}

impl WorkspaceKind for FolderKind {
    fn slug(&self) -> String {
        FOLDER_KIND.into()
    }

    fn prepare(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        let key = key_of(item);
        let resolved = workspace_for(deps, item)?;
        let Some(workspace) = resolved.as_ref().and_then(as_folder_workspace) else {
            return Ok(refused(format!(
                "{key} is on a folder workspace that no longer exists, so there is nowhere for this run to work."
            )));
        };
        let path = workspace["config"]["path"].as_str().unwrap_or_default();
        if let Some(problem) = folder_path_problem(path) {
            return Ok(refused(problem));
        }
        let workspace_id = workspace.get("id").cloned().unwrap_or(Value::Null);
        if workspace["config"]["perItemSubfolder"] != Value::Bool(true) {
            return Ok(prepared(path, FOLDER_KIND, workspace_id));
        }
        let cwd = join(path, key);
        if let Err(message) = mkdir_recursive(&cwd) {
            return Ok(refused(format!(
                "EO could not make {key}'s folder in {}: {}",
                code_span(path)?,
                code_span(&message)?
            )));
        }
        Ok(prepared(&cwd, FOLDER_KIND, workspace_id))
    }

    fn verifier_actions(&self) -> Vec<String> {
        vec![ANY_ACTION.into()]
    }

    fn describes(&self, action: &str, step: &Value) -> Outcome<Option<Vec<String>>> {
        if action != ANY_ACTION {
            return Ok(None);
        }
        Ok(Some(
            declared_outputs(step.get("inputs"))?
                .into_iter()
                .map(|declared| format!("{declared} was produced"))
                .collect(),
        ))
    }

    fn verify(
        &self,
        deps: Deps<'_>,
        action: &str,
        item: &Value,
        run: &Value,
    ) -> Outcome<Option<Value>> {
        if action != ANY_ACTION {
            return Ok(None);
        }
        Self::verify_outputs(deps, item, run).map(Some)
    }

    /// Nothing to let go of: the folder is somebody else's.
    fn release(&self, _deps: Deps<'_>, _request: &ReleaseRequest<'_>) -> Outcome<Value> {
        Ok(json!({}))
    }

    /// The files in the folder that changed while the run was working.
    fn artifacts(&self, deps: Deps<'_>, _item: &Value, run: &Value) -> Outcome<Value> {
        let run_id = run.get("id").and_then(Value::as_str).unwrap_or_default();
        let started_at = runs::get_run(deps.store, run_id)?
            .and_then(|row| present(row.get("startedAt")).cloned());
        let Some(started_at) = started_at else {
            return Ok(json!([]));
        };
        let files = deps.ask(
            "filesUnder",
            vec![
                run["workspace"]["cwd"].clone(),
                json!({ "since": started_at }),
            ],
        )?;
        Ok(file_artifacts(&files))
    }

    /// The workspace, because that is the filesystem two runs would share.
    fn capacity_key_of(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        Ok(workspace_for(deps, item)?
            .and_then(|workspace| present(workspace.get("id")).cloned())
            .unwrap_or(Value::Null))
    }
}

/// Whether a path is a directory, without following a link (`Dirent.isDirectory()`).
pub fn is_real_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|stats| stats.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declared_path_outside_the_folder_is_refused() {
        let root = format!("{SEP}srv{SEP}reports");
        assert_eq!(
            resolve_within(&root, "a/b.docx"),
            Some(format!("{root}{SEP}a{SEP}b.docx"))
        );
        assert_eq!(resolve_within(&root, "../../etc/passwd"), None);
        assert_eq!(resolve_within(&root, "."), Some(root.clone()));
        assert_eq!(
            media_type_for("q3/Report.DOCX"),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(media_type_for(".bashrc"), "application/octet-stream");
    }
}
