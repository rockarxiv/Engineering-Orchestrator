//! `roles/moduleChangeProposals.ts` (EO-813, EO-814): preparing a change to an existing module
//! once, and naming it by id.
//!
//! An assistant or scenario turn stages the module as it is saved
//! ([`ModuleChangeStaging::prepare`]), edits only what it changes ([`ModuleChangeStaging::edit`]),
//! and freezes the result into one `module_change_proposals` row
//! ([`ModuleChangeStaging::freeze`]); its answer then names the proposal's id, which
//! [`draw_referenced_module_change`] turns into a card and [`resolve_module_change_proposal`]
//! reads back for the conversation and run that may use it.
//!
//! **Nothing here changes the module**: staging reads the catalog, freezing writes one proposal
//! row, and Apply on the card is still the only way in. A frozen proposal is its own copy. A
//! staging area belongs to one run on one conversation and is this process's alone, kept in
//! memory: a run's go when it ends, and whatever a crash left is swept at start. A path is relative
//! to the staging directory, may not leave it or pass through a symbolic link, and is held to a
//! size limit.
//!
//! Departure: files are opened without `O_NOFOLLOW` (no portable spelling without a new
//! dependency); the boundary is re-checked on the opened descriptor by device and inode, as the
//! TypeScript's `openedInside` does, which refuses a link swapped in after the check.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::module_change::{
    ChangeCases, canonical, change_base_of, draw_module_change, same_manifest,
};
use super::module_reads::{get_module, list_module_tests};
use super::scenario::scenario_module_id_of;
use crate::core::mcp::write_bridge::refused;
use crate::core::store::sql::{bind, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, runs};
use crate::core::unported::Deps;
use crate::ported::js_trim;

/// `MAX_STAGED_FILE_BYTES`.
pub const MAX_STAGED_FILE_BYTES: usize = 1024 * 1024;
/// `MAX_FROZEN_BYTES`.
pub const MAX_FROZEN_BYTES: i64 = 4 * 1024 * 1024;
/// `MAX_STAGINGS_PER_RUN`.
pub const MAX_STAGINGS_PER_RUN: usize = 20;
/// `STAGED_CODE_FILE`, `STAGED_MANIFEST_FILE`.
pub const STAGED_CODE_FILE: &str = "module.js";
pub const STAGED_MANIFEST_FILE: &str = "manifest.json";
const STAGED_TESTS_DIR: &str = "tests";

const ASSIST: &str = "assist";
const SCENARIO: &str = "scenario";

/// `defaultModuleStagingRoot()`: `~/.eo/module-staging`.
pub fn default_module_staging_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(std::env::temp_dir, PathBuf::from);
    home.join(".eo").join("module-staging")
}

// ── Reading a frozen proposal back ─────────────────────────────

/// `getModuleChangeProposal(db, id)`: the row, its JSON columns parsed.
fn get_module_change_proposal(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let Some(row) = first(
            connection,
            "SELECT id, item_id, run_id, module_id, room, summary, code, manifest, tests, remove_tests, base, created_at \
             FROM module_change_proposals WHERE module_change_proposals.id = ?1",
            &[bound(id)],
        )?
        else {
            return Ok(None);
        };
        Ok(Some(json!({
            "id": js(&row[0]),
            "itemId": js(&row[1]),
            "runId": js(&row[2]),
            "moduleId": js(&row[3]),
            "room": js(&row[4]),
            "summary": js(&row[5]),
            "code": js(&row[6]),
            "manifest": json_column(&row[7], "module_change_proposals.manifest")?,
            "tests": json_column(&row[8], "module_change_proposals.tests")?,
            "removeTests": json_column(&row[9], "module_change_proposals.remove_tests")?,
            "base": json_column(&row[10], "module_change_proposals.base")?,
            "createdAt": js(&row[11]),
        })))
    })
}

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn not_ok(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

/// `resolveModuleChangeProposal(db, proposalId, expected)`: the proposal, for the conversation and
/// run that may use it, or the sentence to post.
pub fn resolve_module_change_proposal(
    store: &Store,
    proposal_id: &str,
    expected: &Value,
) -> Outcome<Value> {
    let row = get_module_change_proposal(store, proposal_id)?;
    let Some(row) = row.filter(|row| row["itemId"] == expected["itemId"]) else {
        return Ok(not_ok(format!(
            "This conversation holds no module-change proposal `{proposal_id}`, so there is nothing to show or apply."
        )));
    };
    if let Some(run_id) = expected.get("runId").filter(|id| !id.is_null())
        && row["runId"] != *run_id
    {
        return Ok(not_ok(format!(
            "Proposal `{proposal_id}` was frozen by another turn of this conversation, so this one cannot name it. Nothing was saved."
        )));
    }
    if let Some(module_id) = expected.get("moduleId").filter(|id| !id.is_null())
        && row["moduleId"] != *module_id
    {
        return Ok(not_ok(format!(
            "Proposal `{proposal_id}` is a change to another module than the one named, so there is nothing to show or apply."
        )));
    }
    let change = core_schemas_assist_rs::port::assist_module_change_safe_parse(json!({
        "summary": row["summary"],
        "code": row["code"],
        "manifest": row["manifest"],
        "moduleId": row["moduleId"],
        "tests": row["tests"],
        "removeTests": row["removeTests"],
    }))
    .map_err(crate::core::store::Thrown)?;
    let room = text(&row, "room");
    if change["success"] != json!(true)
        || !row["base"].is_object()
        || !matches!(room, ASSIST | SCENARIO)
    {
        return Ok(not_ok(format!(
            "Proposal `{proposal_id}` could not be read back whole, so there is nothing to show or apply."
        )));
    }
    Ok(json!({
        "ok": true,
        "proposal": {
            "id": row["id"],
            "itemId": row["itemId"],
            "runId": row["runId"],
            "room": room,
            "change": change["data"],
            "base": row["base"],
            "createdAt": row["createdAt"],
        },
    }))
}

/// `drawReferencedModuleChange(db, proposalId, expected)`: the card an answer naming a frozen
/// proposal becomes, or why there is none. Writes nothing.
pub fn draw_referenced_module_change(
    deps: Deps<'_>,
    proposal_id: &str,
    expected: &Value,
) -> Outcome<Value> {
    let resolved = resolve_module_change_proposal(deps.store, proposal_id, expected)?;
    if resolved["ok"] != json!(true) {
        return Ok(not_ok(format!(
            "{} Freeze the change with module_change_freeze in this turn and name the id it answers with.",
            text(&resolved, "reason")
        )));
    }
    let proposal = &resolved["proposal"];
    if proposal["room"] != expected["room"] {
        return Ok(not_ok(format!(
            "Proposal `{proposal_id}` was frozen in another chat, so this one cannot name it. Nothing was saved."
        )));
    }
    let module = get_module(deps.store, text(&proposal["change"], "moduleId"))?;
    let Some(module) = module.filter(|module| module["archivedAt"].is_null()) else {
        return Ok(not_ok(format!(
            "The module proposal `{proposal_id}` changes is no longer in the catalog, so there is nothing to apply it to. Nothing was saved."
        )));
    };
    let stale = format!(
        "{} has been saved, or its test cases changed, since proposal `{proposal_id}` was prepared, so it would be a diff against a module it was not written for. Nothing was saved. Call module_change_prepare again and make the change against the module as it is now.",
        text(&module, "name")
    );
    let now = change_base_of(&module);
    if now["code"] != proposal["base"]["code"] || now["manifest"] != proposal["base"]["manifest"] {
        return Ok(not_ok(stale));
    }
    let change = &proposal["change"];
    let cases = if proposal["room"] == ASSIST {
        ChangeCases::of(Some(
            &json!({ "tests": change["tests"], "removeTests": change["removeTests"], "requireCases": true }),
        ))
    } else {
        ChangeCases::default()
    };
    let drawn = draw_module_change(deps, Some(&module), change, &cases)?;
    if drawn["ok"] != json!(true) {
        return Ok(drawn);
    }
    let removes = |base: &Value| {
        canonical(
            base.get("removes")
                .filter(|removes| !removes.is_null())
                .unwrap_or(&json!({})),
            false,
        )
    };
    if removes(&drawn["base"]) != removes(&proposal["base"]) {
        return Ok(not_ok(stale));
    }
    Ok(
        json!({ "ok": true, "proposal": proposal, "module": module, "body": drawn["body"], "base": drawn["base"] }),
    )
}

/// The two names W7c asks through `Unported`, answered from the database (`repo::answer`).
pub fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(Value::Null);
    let id = arg(0).as_str().unwrap_or_default().to_owned();
    match function {
        "resolveModuleChangeProposal" => Some(resolve_module_change_proposal(store, &id, &arg(1))),
        "drawReferencedModuleChange" => {
            let rest = crate::core::repo::StoreUnported::new(store, &crate::core::repo::Unwired);
            Some(draw_referenced_module_change(
                Deps::new(store, &rest),
                &id,
                &arg(1),
            ))
        }
        _ => None,
    }
}

// ── The staging areas ─────────────────────────────────────────

/// A staging directory, held to what it was when EO made it: the path the turn was told, the
/// path with every link resolved, and the directory's own identity.
#[derive(Debug, Clone)]
pub struct StagingAnchor {
    pub path: PathBuf,
    pub real: PathBuf,
    identity: (u64, u64),
}

#[cfg(unix)]
fn identity(metadata: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

#[cfg(not(unix))]
fn identity(metadata: &std::fs::Metadata) -> (u64, u64) {
    (
        metadata.len(),
        metadata
            .created()
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |at| at.as_nanos() as u64),
    )
}

/// `anchorOf(directory)`: a directory EO has just made, not a link to one.
pub fn anchor_of(directory: &Path) -> std::io::Result<StagingAnchor> {
    let stat = std::fs::symlink_metadata(directory)?;
    if !stat.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a directory",
            directory.display()
        )));
    }
    Ok(StagingAnchor {
        path: directory.to_path_buf(),
        real: std::fs::canonicalize(directory)?,
        identity: identity(&stat),
    })
}

/// `anchorHolds(anchor)`: still the directory EO made, reached by the same real path.
fn anchor_holds(anchor: &StagingAnchor) -> bool {
    let held = || -> std::io::Result<bool> {
        let at = std::fs::symlink_metadata(&anchor.path)?;
        if !at.is_dir() || identity(&at) != anchor.identity {
            return Ok(false);
        }
        if std::fs::canonicalize(&anchor.path)? != anchor.real {
            return Ok(false);
        }
        let real = std::fs::symlink_metadata(&anchor.real)?;
        Ok(real.is_dir() && identity(&real) == anchor.identity)
    };
    held().unwrap_or(false)
}

const MOVED: &str = "The staging directory is no longer the one EO made — it was moved, replaced or reached through a link — so EO will not read or write in it. Call module_change_prepare again.";

/// `stagedPath(anchor, file)`: the absolute path of a file named relative to the staging
/// directory, or why it is not one.
pub fn staged_path(anchor: &StagingAnchor, file: &str) -> Result<PathBuf, String> {
    let outside = format!(
        "`{file}` is not a file in the staging directory: name it relative to that directory, as module_change_prepare does."
    );
    let bytes = file.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if file.contains('\0') || Path::new(file).is_absolute() || file.starts_with('/') || drive {
        return Err(outside);
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in file.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(outside),
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(outside);
    }
    if !anchor_holds(anchor) {
        return Err(MOVED.to_owned());
    }
    let mut path = anchor.real.clone();
    for part in &parts {
        path.push(part);
    }
    if !path.starts_with(&anchor.real) || path == anchor.real {
        return Err(outside);
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(outside);
    }
    let Some(parent) = path.parent() else {
        return Err(outside);
    };
    match std::fs::canonicalize(parent) {
        Ok(parent) if parent == anchor.real || parent.starts_with(&anchor.real) => Ok(path),
        Ok(_) => Err(outside),
        Err(_) => Err(format!("`{file}` is not in the staging directory.")),
    }
}

/// `openedInside(anchor, file, path, fd)`.
fn opened_inside(anchor: &StagingAnchor, file: &str, path: &Path, opened: &std::fs::File) -> bool {
    match staged_path(anchor, file) {
        Ok(again) if again == path => {}
        _ => return false,
    }
    let (Ok(opened), Ok(there)) = (opened.metadata(), std::fs::symlink_metadata(path)) else {
        return false;
    };
    opened.is_file() && there.is_file() && identity(&opened) == identity(&there)
}

/// `readStaged(anchor, file)`: a staged file's text, through the boundary and the size limit.
fn read_staged(anchor: &StagingAnchor, file: &str) -> Result<String, String> {
    let path = staged_path(anchor, file)?;
    let Ok(stat) = std::fs::symlink_metadata(&path) else {
        return Err(format!("`{file}` is not in the staging directory."));
    };
    if stat.file_type().is_symlink() {
        return Err(format!(
            "`{file}` is a symbolic link, and EO reads only plain files from the staging directory."
        ));
    }
    if !stat.is_file() {
        return Err(format!("`{file}` is not a file."));
    }
    let Ok(mut opened) = std::fs::File::open(&path) else {
        return Err(format!(
            "`{file}` could not be opened as a plain file in the staging directory."
        ));
    };
    if !opened_inside(anchor, file, &path, &opened) {
        return Err(MOVED.to_owned());
    }
    let size = opened
        .metadata()
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if size > MAX_STAGED_FILE_BYTES as u64 {
        return Err(format!(
            "`{file}` is {size} bytes, over the {MAX_STAGED_FILE_BYTES}-byte limit for a staged file."
        ));
    }
    let mut bytes = Vec::new();
    let _ = (&mut opened).take(size).read_to_end(&mut bytes);
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `removeStaging(anchor)`: only the directory EO made, never what its path leads to now.
pub fn remove_staging(anchor: &StagingAnchor) {
    if anchor_holds(anchor) {
        let _ = std::fs::remove_dir_all(&anchor.real);
        return;
    }
    let (Some(parent), Some(real_parent)) = (anchor.path.parent(), anchor.real.parent()) else {
        return;
    };
    if std::fs::canonicalize(parent).ok().as_deref() != Some(real_parent) {
        return;
    }
    if std::fs::symlink_metadata(&anchor.path).is_ok_and(|stat| stat.file_type().is_symlink()) {
        let _ = std::fs::remove_file(&anchor.path);
    }
}

/// `writeStaged(directory, file, text)`: a file EO itself lays out, in the directory it has just made.
fn write_staged(directory: &Path, file: &str, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(directory.join(file))?
        .write_all(text.as_bytes())
}

/// `writeStagedChecked(anchor, file, text)`: a file a turn named, through the boundary and the limit.
fn write_staged_checked(anchor: &StagingAnchor, file: &str, text: &str) -> Result<(), String> {
    if text.len() > MAX_STAGED_FILE_BYTES {
        return Err(format!(
            "That would make `{file}` larger than the {MAX_STAGED_FILE_BYTES}-byte limit for a staged file, so nothing was changed."
        ));
    }
    let path = staged_path(anchor, file)?;
    if let Ok(stat) = std::fs::symlink_metadata(&path) {
        if stat.file_type().is_symlink() {
            return Err(format!(
                "`{file}` is a symbolic link, and EO writes only plain files in the staging directory."
            ));
        }
        if !stat.is_file() {
            return Err(format!("`{file}` is not a file."));
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = (|| -> std::io::Result<bool> {
        let mut opened = options.open(&path)?;
        if !opened_inside(anchor, file, &path, &opened) {
            return Ok(false);
        }
        opened.set_len(0)?;
        opened.write_all(text.as_bytes())?;
        Ok(true)
    })();
    match written {
        Ok(true) => Ok(()),
        Ok(false) => Err(MOVED.to_owned()),
        Err(error) => Err(format!("`{file}` could not be written: {error}")),
    }
}

fn test_file(test_id: &str) -> String {
    format!("{STAGED_TESTS_DIR}/{test_id}.js")
}

/// One staging area: whose it is, what it holds and what it was staged against.
#[derive(Debug, Clone)]
struct Staging {
    id: String,
    item_id: String,
    run_id: String,
    module_id: String,
    room: &'static str,
    base: Value,
    directory: StagingAnchor,
}

/// `createModuleChangeStaging({ db, root })`: the staging areas of this process.
pub struct ModuleChangeStaging {
    root: PathBuf,
    stagings: RefCell<Vec<Staging>>,
}

const NOT_SERVED: &str = "Only a turn in the assistant's chat or a module's scenario chat may prepare a module change, so nothing was staged.";

/// A `z.string().trim().min(1)` field: the trimmed text, or why not.
fn trimmed(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(Value::String(text)) => {
            let text = js_trim(text);
            if text.is_empty() {
                Err("Too small: expected string to have >=1 characters".into())
            } else {
                Ok(Some(text.to_owned()))
            }
        }
        Some(other) => Err(crate::ported::expected("string", Some(other))),
    }
}

/// The keys a strict object does not take, as zod 4 says them.
fn unrecognized(fields: &Map<String, Value>, known: &[&str]) -> Option<String> {
    let unknown: Vec<String> = fields
        .keys()
        .filter(|key| !known.contains(&key.as_str()))
        .map(|key| format!("\"{key}\""))
        .collect();
    match unknown.len() {
        0 => None,
        1 => Some(format!("Unrecognized key: {}", unknown[0])),
        _ => Some(format!("Unrecognized keys: {}", unknown.join(", "))),
    }
}

impl ModuleChangeStaging {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            stagings: RefCell::new(Vec::new()),
        }
    }

    /// `roomOf(db, caller)`: the room a run's turn is in, with its item.
    fn room_of(
        store: &Store,
        item_id: &str,
        run_id: &str,
    ) -> Outcome<Option<(&'static str, Value)>> {
        let item =
            store.read(|connection| crate::core::store::items::get_item(connection, item_id))?;
        let run = runs::get_run(store, run_id)?;
        let (Some(item), Some(run)) = (item, run) else {
            return Ok(None);
        };
        if run["itemId"] != item["id"] {
            return Ok(None);
        }
        Ok(match (text(&run, "action"), text(&item, "stepId")) {
            (ASSIST, ASSIST) => Some((ASSIST, item)),
            (SCENARIO, SCENARIO) => Some((SCENARIO, item)),
            _ => None,
        })
    }

    /// `stagingFor(caller, stagingId)`.
    fn staging_for(&self, item_id: &str, run_id: &str, staging_id: &str) -> Result<Staging, Value> {
        self.stagings
            .borrow()
            .iter()
            .find(|staging| staging.id == staging_id && staging.item_id == item_id && staging.run_id == run_id)
            .cloned()
            .ok_or_else(|| {
                refused(
                    "STAGING_NOT_FOUND",
                    format!("This run prepared no staging area `{staging_id}` — an id is good only in the run that prepared it, and staging is cleared when a run ends. Call module_change_prepare again."),
                )
            })
    }

    /// `prepare(caller, args)`.
    pub fn prepare(
        &self,
        store: &Store,
        item_id: &str,
        run_id: &str,
        args: &Value,
    ) -> Outcome<Value> {
        let invalid = || {
            refused(
                "INVALID_ARGUMENT",
                "module_change_prepare takes `moduleId`, a module's id as modules_list gives it, and nothing else.",
            )
        };
        let Value::Object(fields) = args else {
            return Ok(invalid());
        };
        if unrecognized(fields, &["moduleId"]).is_some() {
            return Ok(invalid());
        }
        let Ok(mut module_id) = trimmed(fields.get("moduleId")) else {
            return Ok(invalid());
        };
        let Some((room, item)) = Self::room_of(store, item_id, run_id)? else {
            return Ok(refused("TOOL_NOT_SERVED", NOT_SERVED));
        };
        if room == SCENARIO {
            let Some(own) = scenario_module_id_of(&item) else {
                return Ok(refused(
                    "MODULE_NOT_FOUND",
                    "This scenario chat names no module, so there is nothing to stage.",
                ));
            };
            if let Some(asked) = &module_id
                && *asked != own
            {
                return Ok(refused(
                    "WRONG_MODULE",
                    format!(
                        "A scenario chat changes only its own module (`{own}`), so `{asked}` was not staged."
                    ),
                ));
            }
            module_id = Some(own);
        }
        let Some(module_id) = module_id else {
            return Ok(refused(
                "INVALID_ARGUMENT",
                "module_change_prepare needs `moduleId` here: the id of the module to change, as modules_list gives it.",
            ));
        };
        let module = get_module(store, &module_id)?;
        let Some(module) = module.filter(|module| module["archivedAt"].is_null()) else {
            return Ok(refused(
                "MODULE_NOT_FOUND",
                format!(
                    "The catalog holds no module `{module_id}` — use an id modules_list gives — so nothing was staged."
                ),
            ));
        };
        if self
            .stagings
            .borrow()
            .iter()
            .filter(|staging| staging.run_id == run_id)
            .count()
            >= MAX_STAGINGS_PER_RUN
        {
            return Ok(refused(
                "TOO_MANY_STAGINGS",
                format!(
                    "This run already holds {MAX_STAGINGS_PER_RUN} staging areas. Freeze or reuse one you prepared instead of preparing another."
                ),
            ));
        }
        let id = store.new_id();
        let directory = self.root.join(&id);
        let tests = if room == ASSIST {
            list_module_tests(store, text(&module, "id"))?
        } else {
            Vec::new()
        };
        let made = (|| -> std::io::Result<StagingAnchor> {
            let tests_directory = directory.join(STAGED_TESTS_DIR);
            std::fs::create_dir_all(&tests_directory)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for made in [&directory, &tests_directory] {
                    std::fs::set_permissions(made, std::fs::Permissions::from_mode(0o700))?;
                }
            }
            let anchor = anchor_of(&directory)?;
            write_staged(&anchor.real, STAGED_CODE_FILE, text(&module, "code"))?;
            write_staged(
                &anchor.real,
                STAGED_MANIFEST_FILE,
                &format!("{}\n", canonical(&module["manifest"], true)),
            )?;
            for test in &tests {
                write_staged(
                    &anchor.real,
                    &test_file(text(test, "id")),
                    text(test, "source"),
                )?;
            }
            Ok(anchor)
        })();
        let anchor = match made {
            Ok(anchor) => anchor,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&directory);
                return Ok(refused(
                    "STAGING_FAILED",
                    format!(
                        "EO could not stage {}, so nothing was staged: {error}",
                        text(&module, "name")
                    ),
                ));
            }
        };
        self.stagings.borrow_mut().push(Staging {
            id: id.clone(),
            item_id: item_id.to_owned(),
            run_id: run_id.to_owned(),
            module_id: text(&module, "id").to_owned(),
            room,
            base: change_base_of(&module),
            directory: anchor,
        });
        let shown = directory.to_string_lossy().into_owned();
        let mut files = vec![json!(STAGED_CODE_FILE), json!(STAGED_MANIFEST_FILE)];
        files.extend(tests.iter().map(|test| json!(test_file(text(test, "id")))));
        let lines: Vec<String> = tests
            .iter()
            .map(|test| {
                format!(
                    "- `{}`: “{}” (id {})",
                    test_file(text(test, "id")),
                    text(test, "description"),
                    text(test, "id")
                )
            })
            .collect();
        let cases = if room == ASSIST {
            if tests.is_empty() {
                " It has no test cases.".to_owned()
            } else {
                format!(" Its test cases are:\n{}", lines.join("\n"))
            }
        } else {
            String::new()
        };
        let freeze_extra = if room == ASSIST {
            ", plus `tests` to add or replace (each with `source` or a staged `file`) and `removeTests`, the ids of cases to delete"
        } else {
            ""
        };
        let said = [
            format!("EO staged {} (`{}`) as it is saved, under staging id {id}, in {shown}. Nothing about the module has changed.", text(&module, "name"), text(&module, "slug")),
            format!("Its code is `{STAGED_CODE_FILE}` and its manifest `{STAGED_MANIFEST_FILE}`.{cases}"),
            format!("Change only what the change needs, with module_change_edit — or your own file tools, inside that directory — and leave the rest as it is. Then call module_change_freeze with this staging id and a summary{freeze_extra}. It answers with a proposal id for your answer to name."),
        ]
        .join("\n\n");
        Ok(json!({
            "ok": true,
            "text": said,
            "data": {
                "stagingId": id,
                "moduleId": module["id"],
                "directory": shown,
                "files": files,
                "tests": tests.iter().map(|test| json!({ "id": test["id"], "description": test["description"], "file": test_file(text(test, "id")) })).collect::<Vec<_>>(),
            },
        }))
    }

    /// `edit(caller, args)`.
    pub fn edit(&self, store: &Store, item_id: &str, run_id: &str, args: &Value) -> Outcome<Value> {
        let invalid = || {
            refused(
                "INVALID_ARGUMENT",
                "module_change_edit takes `stagingId`, `file` (a staged file's path) and either `edits` ([{ old_text, new_text }]) or `content`, and nothing else.",
            )
        };
        let Value::Object(fields) = args else {
            return Ok(invalid());
        };
        if unrecognized(fields, &["stagingId", "file", "edits", "content"]).is_some() {
            return Ok(invalid());
        }
        let (Ok(Some(staging_id)), Ok(Some(file))) = (
            trimmed(fields.get("stagingId")),
            trimmed(fields.get("file")),
        ) else {
            return Ok(invalid());
        };
        let content = match fields.get("content") {
            None => None,
            Some(Value::String(content)) => Some(content.clone()),
            Some(_) => return Ok(invalid()),
        };
        let edits = match fields.get("edits") {
            None => None,
            Some(Value::Array(edits)) if !edits.is_empty() => {
                let mut read = Vec::new();
                for edit in edits {
                    let Value::Object(edit) = edit else {
                        return Ok(invalid());
                    };
                    match (edit.get("old_text"), edit.get("new_text")) {
                        (Some(Value::String(old)), Some(Value::String(new)))
                            if !old.is_empty() && edit.len() == 2 =>
                        {
                            read.push((old.clone(), new.clone()));
                        }
                        _ => return Ok(invalid()),
                    }
                }
                Some(read)
            }
            Some(_) => return Ok(invalid()),
        };
        if edits.is_none() == content.is_none() {
            return Ok(invalid());
        }
        if Self::room_of(store, item_id, run_id)?.is_none() {
            return Ok(refused("TOOL_NOT_SERVED", NOT_SERVED));
        }
        let staging = match self.staging_for(item_id, run_id, &staging_id) {
            Ok(staging) => staging,
            Err(answer) => return Ok(answer),
        };
        let said = match content {
            Some(content) => content,
            None => {
                let mut said = match read_staged(&staging.directory, &file) {
                    Ok(said) => said,
                    Err(problem) => return Ok(refused("FILE_REFUSED", problem)),
                };
                for (index, (old, new)) in edits.unwrap_or_default().iter().enumerate() {
                    let at = said.find(old.as_str());
                    // `indexOf(old_text, at + 1)`: a second occurrence, overlapping or not.
                    let twice = at.is_some_and(|at| {
                        let next = at + said[at..].chars().next().map_or(1, char::len_utf8);
                        said[next..].contains(old.as_str())
                    });
                    let Some(at) = at.filter(|_| !twice) else {
                        return Ok(refused(
                            "EDIT_NOT_UNIQUE",
                            format!(
                                "Edit {}'s `old_text` occurs {} in `{file}` as the edits before it left it, so nothing was changed. Quote the text exactly, with enough around it to be unique.",
                                index + 1,
                                if at.is_none() {
                                    "nowhere"
                                } else {
                                    "more than once"
                                }
                            ),
                        ));
                    };
                    said = format!("{}{new}{}", &said[..at], &said[at + old.len()..]);
                }
                said
            }
        };
        if let Err(problem) = write_staged_checked(&staging.directory, &file, &said) {
            return Ok(refused("FILE_REFUSED", problem));
        }
        Ok(json!({
            "ok": true,
            "text": format!("EO changed `{file}` in staging {}. Nothing about the module has changed.", staging.id),
            "data": { "stagingId": staging.id, "file": file, "bytes": said.len() },
        }))
    }

    /// `freeze(caller, args)`.
    pub fn freeze(
        &self,
        deps: Deps<'_>,
        item_id: &str,
        run_id: &str,
        args: &Value,
    ) -> Outcome<Value> {
        let store = deps.store;
        let parsed = match freeze_args(args) {
            Ok(parsed) => parsed,
            Err(issues) => {
                return Ok(refused(
                    "INVALID_ARGUMENT",
                    format!(
                        "module_change_freeze takes `stagingId`, `summary` and, in the assistant's chat, `tests` and `removeTests`: {}",
                        issues.join("; ")
                    ),
                ));
            }
        };
        if Self::room_of(store, item_id, run_id)?.is_none() {
            return Ok(refused("TOOL_NOT_SERVED", NOT_SERVED));
        }
        let staging = match self.staging_for(item_id, run_id, &parsed.staging_id) {
            Ok(staging) => staging,
            Err(answer) => return Ok(answer),
        };
        if staging.room == SCENARIO && (!parsed.tests.is_empty() || !parsed.remove_tests.is_empty())
        {
            return Ok(refused(
                "INVALID_ARGUMENT",
                "A scenario chat's change carries code and manifest alone — this chat writes test cases directly — so nothing was frozen. Leave out `tests` and `removeTests`.",
            ));
        }
        let module = get_module(store, &staging.module_id)?;
        let Some(module) = module.filter(|module| module["archivedAt"].is_null()) else {
            return Ok(refused(
                "MODULE_NOT_FOUND",
                "The module this staging area holds is no longer in the catalog, so nothing was frozen.",
            ));
        };
        let current = change_base_of(&module);
        if current["code"] != staging.base["code"]
            || current["manifest"] != staging.base["manifest"]
        {
            return Ok(refused(
                "STALE_STAGING",
                format!(
                    "{} has been saved since it was staged, so nothing was frozen. Call module_change_prepare again and make the change against it as it is now.",
                    text(&module, "name")
                ),
            ));
        }
        let mut budget = MAX_FROZEN_BYTES;
        let mut take = |file: &str| -> Result<String, String> {
            let said = read_staged(&staging.directory, file)?;
            budget -= said.len() as i64;
            if budget < 0 {
                return Err(format!(
                    "Together the files this freeze reads are more than {MAX_FROZEN_BYTES} bytes, which is far beyond any module."
                ));
            }
            Ok(said)
        };
        let code = match take(STAGED_CODE_FILE) {
            Ok(code) => code,
            Err(problem) => {
                return Ok(refused(
                    "FILE_REFUSED",
                    format!("{problem} Nothing was frozen."),
                ));
            }
        };
        let manifest_text = match take(STAGED_MANIFEST_FILE) {
            Ok(said) => said,
            Err(problem) => {
                return Ok(refused(
                    "FILE_REFUSED",
                    format!("{problem} Nothing was frozen."),
                ));
            }
        };
        let manifest: Value = match serde_json::from_str(&manifest_text) {
            Ok(manifest) => manifest,
            Err(error) => {
                return Ok(refused(
                    "INVALID_MANIFEST",
                    format!(
                        "`{STAGED_MANIFEST_FILE}` is not JSON ({error}), so nothing was frozen. Fix it with module_change_edit."
                    ),
                ));
            }
        };
        let mut cases = Vec::new();
        for (description, source, file) in &parsed.tests {
            if let Some(source) = source {
                cases.push(json!({ "description": description, "source": source }));
                continue;
            }
            match take(file.as_deref().unwrap_or_default()) {
                Ok(said) => cases.push(json!({ "description": description, "source": said })),
                Err(problem) => {
                    return Ok(refused(
                        "FILE_REFUSED",
                        format!("{problem} Nothing was frozen."),
                    ));
                }
            }
        }
        let candidate = json!({
            "summary": parsed.summary,
            "code": code,
            "manifest": if same_manifest(&module["manifest"], &manifest) { Value::Null } else { manifest },
            "moduleId": module["id"],
            "tests": cases,
            "removeTests": parsed.remove_tests,
        });
        let shaped = core_schemas_assist_rs::port::assist_module_change_safe_parse(candidate)
            .map_err(crate::core::store::Thrown)?;
        if shaped["success"] != json!(true) {
            let problems: Vec<String> = shaped["issues"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|issue| {
                    let path: Vec<String> = issue["path"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|part| {
                            part.as_str()
                                .map_or_else(|| part.to_string(), str::to_owned)
                        })
                        .collect();
                    let at = if path.is_empty() {
                        String::new()
                    } else {
                        format!("`{}`: ", path.join("."))
                    };
                    format!("{at}{}", text(issue, "message"))
                })
                .collect();
            return Ok(refused(
                "INVALID_CHANGE",
                format!(
                    "The staged change does not hold to a module change's rules, so nothing was frozen: {}.",
                    problems.join("; ")
                ),
            ));
        }
        let data = &shaped["data"];
        let change = if staging.room == ASSIST {
            json!({ "tests": data["tests"], "removeTests": data["removeTests"], "moduleId": data["moduleId"], "summary": data["summary"], "code": data["code"], "manifest": data["manifest"] })
        } else {
            json!({ "tests": [], "removeTests": [], "moduleId": module["id"], "summary": data["summary"], "code": data["code"], "manifest": data["manifest"] })
        };
        let cases_of = if staging.room == ASSIST {
            ChangeCases::of(Some(
                &json!({ "tests": change["tests"], "removeTests": change["removeTests"], "requireCases": true }),
            ))
        } else {
            ChangeCases::default()
        };
        let drawn = draw_module_change(deps, Some(&module), &change, &cases_of)?;
        if drawn["ok"] != json!(true) {
            return Ok(refused(
                "INVALID_CHANGE",
                format!(
                    "EO did not freeze this proposal. {}",
                    text(&drawn, "reason")
                ),
            ));
        }
        let id = store.new_id();
        let now = store.now();
        store.write(|connection| {
            connection.execute(
                "INSERT INTO module_change_proposals (id, item_id, run_id, module_id, room, summary, code, manifest, tests, remove_tests, base, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params_from_iter([
                    bound(&id),
                    bound(item_id),
                    bound(run_id),
                    bind(&module["id"]),
                    bound(staging.room),
                    bind(&change["summary"]),
                    bind(&change["code"]),
                    if change["manifest"].is_null() { Sql::Null } else { Sql::Text(change["manifest"].to_string()) },
                    Sql::Text(change["tests"].to_string()),
                    Sql::Text(change["removeTests"].to_string()),
                    Sql::Text(drawn["base"].to_string()),
                    Sql::Integer(now),
                ]),
            )
        })?;
        let count = |key: &str| change[key].as_array().map_or(0, Vec::len);
        Ok(json!({
            "ok": true,
            "text": format!("EO froze this change to {} as proposal {id}. It is kept whole — later edits to the staging files do not change it — and nothing about the module has changed: it is applied only when the person presses Apply on the card. Name this proposal id in your answer instead of restating the code.", text(&module, "name")),
            "data": {
                "proposalId": id,
                "moduleId": module["id"],
                "codeChanged": change["code"] != module["code"],
                "manifestChanged": !change["manifest"].is_null(),
                "tests": count("tests"),
                "removeTests": count("removeTests"),
                "codeBytes": text(&change, "code").len(),
            },
        }))
    }

    /// `releaseRun(runId)`: a run's staging areas go; its proposals stay.
    pub fn release_run(&self, run_id: &str) {
        let released: Vec<Staging> = {
            let mut stagings = self.stagings.borrow_mut();
            let (released, kept): (Vec<Staging>, Vec<Staging>) = stagings
                .drain(..)
                .partition(|staging| staging.run_id == run_id);
            *stagings = kept;
            released
        };
        for staging in released {
            remove_staging(&staging.directory);
        }
    }

    /// `sweep()`: every staging area, kept or abandoned, at start.
    pub fn sweep(&self) {
        self.stagings.borrow_mut().clear();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `ModuleChangeFreezeArgsSchema`, read.
struct FreezeArgs {
    staging_id: String,
    summary: String,
    tests: Vec<(String, Option<String>, Option<String>)>,
    remove_tests: Vec<String>,
}

/// `ModuleChangeFreezeArgsSchema.safeParse(args)`: the call, or zod 4's issue messages.
fn freeze_args(args: &Value) -> Result<FreezeArgs, Vec<String>> {
    let Value::Object(fields) = args else {
        return Err(vec![crate::ported::expected("object", Some(args))]);
    };
    let mut issues = Vec::new();
    let required = |key: &str, issues: &mut Vec<String>| match trimmed(fields.get(key)) {
        Ok(Some(text)) => text,
        Ok(None) => {
            issues.push(crate::ported::expected("string", None));
            String::new()
        }
        Err(issue) => {
            issues.push(issue);
            String::new()
        }
    };
    let staging_id = required("stagingId", &mut issues);
    let summary = required("summary", &mut issues);
    let mut tests = Vec::new();
    match fields.get("tests") {
        None => {}
        Some(Value::Array(entries)) => {
            for entry in entries {
                let Value::Object(test) = entry else {
                    issues.push(crate::ported::expected("object", Some(entry)));
                    continue;
                };
                let before = issues.len();
                let description = match trimmed(test.get("description")) {
                    Ok(Some(text)) => text,
                    Ok(None) => {
                        issues.push(crate::ported::expected("string", None));
                        String::new()
                    }
                    Err(issue) => {
                        issues.push(issue);
                        String::new()
                    }
                };
                let source = match test.get("source") {
                    None => None,
                    Some(Value::String(source)) if !source.is_empty() => Some(source.clone()),
                    Some(Value::String(_)) => {
                        issues.push("Too small: expected string to have >=1 characters".into());
                        None
                    }
                    Some(other) => {
                        issues.push(crate::ported::expected("string", Some(other)));
                        None
                    }
                };
                let file = trimmed(test.get("file")).unwrap_or_else(|issue| {
                    issues.push(issue);
                    None
                });
                if let Some(issue) = unrecognized(test, &["description", "source", "file"]) {
                    issues.push(issue);
                }
                if issues.len() == before && source.is_none() == file.is_none() {
                    issues.push("Each test gives either `source` or `file`.".into());
                }
                tests.push((description, source, file));
            }
        }
        Some(other) => issues.push(crate::ported::expected("array", Some(other))),
    }
    let mut remove_tests = Vec::new();
    match fields.get("removeTests") {
        None => {}
        Some(Value::Array(entries)) => {
            for entry in entries {
                match trimmed(Some(entry)) {
                    Ok(Some(id)) => remove_tests.push(id),
                    Ok(None) => {}
                    Err(issue) => issues.push(issue),
                }
            }
        }
        Some(other) => issues.push(crate::ported::expected("array", Some(other))),
    }
    if let Some(issue) = unrecognized(fields, &["stagingId", "summary", "tests", "removeTests"]) {
        issues.push(issue);
    }
    if issues.is_empty() {
        Ok(FreezeArgs {
            staging_id,
            summary,
            tests,
            remove_tests,
        })
    } else {
        Err(issues)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staged_path_stays_in_the_staging_directory() {
        let root = std::env::temp_dir().join(format!("eo-s6-staging-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests")).expect("made");
        let anchor = anchor_of(&root).expect("anchored");
        assert!(staged_path(&anchor, "module.js").is_ok());
        assert!(staged_path(&anchor, "tests/a.js").is_ok());
        for outside in ["../x", "/etc/passwd", ".", "C:/x", "a/../../x"] {
            assert!(staged_path(&anchor, outside).is_err(), "{outside}");
        }
        write_staged_checked(&anchor, "module.js", "export default 1;").expect("written");
        assert_eq!(
            read_staged(&anchor, "module.js"),
            Ok("export default 1;".to_owned())
        );
        remove_staging(&anchor);
        assert!(!root.exists());
    }

    #[test]
    fn freeze_s_arguments_are_read_as_zod_reads_them() {
        assert!(
            freeze_args(&json!({ "stagingId": " s ", "summary": "Fix." }))
                .is_ok_and(|parsed| parsed.staging_id == "s")
        );
        assert_eq!(
            freeze_args(
                &json!({ "stagingId": "s", "summary": "", "tests": [{ "description": "d" }] })
            )
            .err(),
            Some(vec![
                "Too small: expected string to have >=1 characters".to_owned(),
                "Each test gives either `source` or `file`.".to_owned(),
            ])
        );
    }
}
