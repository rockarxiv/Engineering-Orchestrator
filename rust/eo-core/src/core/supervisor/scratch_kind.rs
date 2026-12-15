//! `scratchKind.ts`: a directory per run, and nothing afterwards (EO-299) — `mkdtemp` under
//! `~/.eo/scratch` named for the item, everything in it the run's output, nothing verified, and
//! the directory removed once what was in it is EO's, when its item settles, or by the sweep once
//! no run can return to it.
//!
//! Made synchronously, as `mkdirSync` and `mkdtempSync` made it: `<root>/<item key>-XXXXXX`, six
//! characters from `[A-Za-z0-9]` as libuv picks them. The directories are listed in the order
//! libuv's `scandir` hands them to Node (bytewise). `resumableRunCwds`, `getItemByKey`,
//! `workspaceFor` and `filesUnder` are asked through [`Deps`].

use serde_json::{Value, json};

use super::builtins::{ReleaseRequest, WorkspaceKind, prepared, refused};
use super::folder_kind::{
    SEP, code_span, file_artifacts, is_real_directory, join, mkdir_recursive, node_fs_message,
    workspace_for,
};
use super::none_kind::remove_all;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::{Deps, is_undefined};

/// The `scratch` kind's slug (`SCRATCH_KIND`).
pub const SCRATCH_KIND: &str = "scratch";

/// `defaultScratchRoot()`: `~/.eo/scratch`.
pub fn default_scratch_root() -> String {
    std::env::home_dir()
        .unwrap_or_default()
        .join(".eo")
        .join("scratch")
        .to_string_lossy()
        .into_owned()
}

const TEMPLATE_CHARACTERS: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// `mkdtempSync(prefix)`: `prefix` and six random characters, made exclusively.
pub fn make_temp_directory(prefix: &str) -> Result<String, String> {
    let mut last = None;
    for _ in 0..100 {
        let random = uuid::Uuid::now_v7();
        let suffix: String = random.as_bytes()[10..16]
            .iter()
            .map(|byte| {
                char::from(TEMPLATE_CHARACTERS[usize::from(*byte) % TEMPLATE_CHARACTERS.len()])
            })
            .collect();
        let path = format!("{prefix}{suffix}");
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => last = Some(error),
            Err(error) => {
                return Err(node_fs_message(
                    &error,
                    "mkdtemp",
                    &format!("{prefix}XXXXXX"),
                ));
            }
        }
    }
    let error = last.unwrap_or_else(|| std::io::Error::from(std::io::ErrorKind::AlreadyExists));
    Err(node_fs_message(
        &error,
        "mkdtemp",
        &format!("{prefix}XXXXXX"),
    ))
}

/// `scratchWorkspaceKind({ db, root })`.
#[derive(Clone)]
pub struct ScratchKind {
    root: String,
}

impl Default for ScratchKind {
    fn default() -> Self {
        Self::new(default_scratch_root())
    }
}

impl ScratchKind {
    pub fn new(root: impl Into<String>) -> Self {
        Self { root: root.into() }
    }

    /// Every scratch directory currently on disk, absolute; none when the root is missing.
    fn existing_directories(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| is_real_directory(&entry.path()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|name| join(&self.root, &name))
            .collect()
    }

    /// Which item a directory was made for: what precedes its last seven characters.
    fn item_key_of(&self, directory: &str) -> Option<String> {
        let units: Vec<u16> = directory.encode_utf16().collect();
        let root = self.root.encode_utf16().count();
        let name = units.get(root + 1..).unwrap_or_default();
        (name.len() > 7).then(|| String::from_utf16_lossy(&name[..name.len() - 7]))
    }
}

impl WorkspaceKind for ScratchKind {
    fn slug(&self) -> String {
        SCRATCH_KIND.into()
    }

    /// A fresh directory, every time.
    fn prepare(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        let key = item.get("key").and_then(Value::as_str).unwrap_or_default();
        // One `try`, as the TypeScript's: a throw from the resolution is a refusal too.
        let made = mkdir_recursive(&self.root)
            .and_then(|()| make_temp_directory(&join(&self.root, &format!("{key}-"))))
            .and_then(|cwd| {
                let workspace = workspace_for(deps, item).map_err(|Thrown(message)| message)?;
                Ok((cwd, workspace))
            });
        match made {
            Ok((cwd, workspace)) => {
                let workspace_id = workspace
                    .and_then(|workspace| workspace.get("id").cloned())
                    .filter(|id| !is_undefined(id))
                    .unwrap_or(Value::Null);
                Ok(prepared(&cwd, SCRATCH_KIND, workspace_id))
            }
            Err(message) => Ok(refused(format!(
                "EO could not make a scratch directory for {key} in {}: {}",
                code_span(&self.root)?,
                code_span(&message)?
            ))),
        }
    }

    /// No checks, and an empty record is how that is said (EO-297).
    fn verifier_actions(&self) -> Vec<String> {
        Vec::new()
    }

    fn describes(&self, _action: &str, _step: &Value) -> Outcome<Option<Vec<String>>> {
        Ok(None)
    }

    fn verify(&self, _: Deps<'_>, _: &str, _: &Value, _: &Value) -> Outcome<Option<Value>> {
        Ok(None)
    }

    /// The directories go, once nothing can return to them, and only those this installation's
    /// items account for.
    fn release(&self, deps: Deps<'_>, request: &ReleaseRequest<'_>) -> Outcome<Value> {
        if let ReleaseRequest::Collected { workspace, .. } = request {
            let cwd = workspace["cwd"].as_str().unwrap_or_default();
            if cwd.starts_with(&format!("{}{SEP}", self.root))
                && let Err(error) = remove_all(cwd)
            {
                eprintln!(
                    "[eo] could not remove the scratch directory {cwd}: {}",
                    node_fs_message(&error, "rm", cwd)
                );
            }
            return Ok(json!({}));
        }

        let resumable: Vec<String> = deps
            .ask("resumableRunCwds", Vec::new())?
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|cwd| cwd.as_str().map(str::to_owned))
            .collect();

        for directory in self.existing_directories() {
            let Some(item_key) = self.item_key_of(&directory) else {
                continue;
            };
            let skip = match request {
                ReleaseRequest::Settled { item, .. } => {
                    item.get("key").and_then(Value::as_str) != Some(item_key.as_str())
                }
                ReleaseRequest::Stale { has_active_run } => has_active_run(&item_key)?,
                ReleaseRequest::Collected { .. } => true,
            };
            if skip || resumable.contains(&directory) {
                continue;
            }
            if deps
                .find("getItemByKey", vec![Value::String(item_key.clone())])?
                .is_none()
            {
                continue;
            }
            if let Err(error) = remove_all(&directory) {
                eprintln!(
                    "[eo] could not remove the scratch directory {directory}: {}",
                    node_fs_message(&error, "rm", &directory)
                );
            }
        }
        Ok(json!({}))
    }

    /// Every file in the directory, as the item's output.
    fn artifacts(&self, deps: Deps<'_>, _item: &Value, run: &Value) -> Outcome<Value> {
        let files = deps.ask("filesUnder", vec![run["workspace"]["cwd"].clone()])?;
        Ok(file_artifacts(&files))
    }

    /// In no bucket at all.
    fn capacity_key_of(&self, _: Deps<'_>, _: &Value) -> Outcome<Value> {
        Ok(Value::Null)
    }
}
