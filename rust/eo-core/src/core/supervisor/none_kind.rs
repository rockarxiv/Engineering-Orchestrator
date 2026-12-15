//! `noneKind.ts`: no disk at all, as a workspace kind (EO-296) — an empty directory per item,
//! made if it is not there, lending nothing, checking nothing, producing nothing, and removed when
//! the item settles. The core's own kind, so a core with no pack installed still has somewhere to
//! put a run.
//!
//! The directory is made synchronously, as `mkdirSync` made it: `<root>/<item key>`.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::builtins::{ReleaseRequest, WorkspaceKind, prepared};
use super::folder_kind::{join, mkdir_recursive, node_fs_message};
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

/// The `none` kind's slug (`NONE_KIND`).
pub const NONE_KIND: &str = "none";

/// `defaultNoDiskRoot()`: `~/.eo/no-disk`.
pub fn default_no_disk_root() -> String {
    std::env::home_dir()
        .unwrap_or_default()
        .join(".eo")
        .join("no-disk")
        .to_string_lossy()
        .into_owned()
}

/// `noneWorkspaceKind(root)`.
#[derive(Clone)]
pub struct NoneKind {
    root: String,
}

impl Default for NoneKind {
    fn default() -> Self {
        Self::new(default_no_disk_root())
    }
}

impl NoneKind {
    pub fn new(root: impl Into<String>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> PathBuf {
        PathBuf::from(&self.root)
    }

    /// One directory per item, made if it is not there.
    fn directory_for(&self, item: &Value) -> Outcome<String> {
        let path = join(
            &self.root,
            item.get("key").and_then(Value::as_str).unwrap_or_default(),
        );
        mkdir_recursive(&path).map_err(Thrown)?;
        Ok(path)
    }
}

impl WorkspaceKind for NoneKind {
    fn slug(&self) -> String {
        NONE_KIND.into()
    }

    fn prepare(&self, _deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        Ok(prepared(&self.directory_for(item)?, NONE_KIND, Value::Null))
    }

    /// Nothing to check, for any action.
    fn verifier_actions(&self) -> Vec<String> {
        Vec::new()
    }

    fn describes(&self, _action: &str, _step: &Value) -> Outcome<Option<Vec<String>>> {
        Ok(None)
    }

    fn verify(&self, _: Deps<'_>, _: &str, _: &Value, _: &Value) -> Outcome<Option<Value>> {
        Ok(None)
    }

    /// The directory goes when the item settles; the sweep leaves it alone.
    fn release(&self, _deps: Deps<'_>, request: &ReleaseRequest<'_>) -> Outcome<Value> {
        if let ReleaseRequest::Settled { item, .. } = request {
            let path = join(
                &self.root,
                item.get("key").and_then(Value::as_str).unwrap_or_default(),
            );
            // `rmSync(path, { recursive: true, force: true })`: a directory that is not there is
            // not an error, and any other failure throws, as `rmSync` does.
            remove_all(&path).map_err(|error| Thrown(node_fs_message(&error, "rm", &path)))?;
        }
        Ok(json!({}))
    }

    fn artifacts(&self, _: Deps<'_>, _: &Value, _: &Value) -> Outcome<Value> {
        Ok(json!([]))
    }

    /// In no bucket at all.
    fn capacity_key_of(&self, _: Deps<'_>, _: &Value) -> Outcome<Value> {
        Ok(Value::Null)
    }
}

/// `rmSync(path, { recursive: true, force: true })`: whatever is there goes, a link as itself.
pub fn remove_all(path: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(stats) if stats.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
