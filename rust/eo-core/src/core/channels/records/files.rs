//! Files, and the machine's dialogs around them: `attachments:stage`, `attachments:discard`,
//! `attachments:pick`, `attachments:preview`, `attachments:open`, `attachments:save`,
//! `attachments:delete`, `items:addAttachments`, `items:removeAttachment` (`attachments/
//! storage.ts`, `ipc/attachmentCommands.ts`, `ipc/itemAttachmentCommands.ts` and their inline
//! handlers), `items:exportOutput` (`ipc/outputCommands.ts`), `dialog:pickDirectory` and
//! `debug:window` (`ipc/debugCommands.ts`).
//!
//! The dialogs and the opener are the shell's, asked through the core's [`Machine`] as
//! `platform/shell.ts` asks them over the link: `pickDirectory`, `pickFile`, `saveFile` and
//! `openPath` with the answer read back, a question that cannot be asked answered with the
//! TypeScript's fallback (no folder, no files, no destination, "EO's shell could not open it.");
//! `openDebug` told. The stored bytes live under `<userData>/attachments` as `AttachmentStorage`
//! keeps them ([`RunFileStore`]).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::core::channels::checks::Acting;
use crate::core::machine::Machine;
use crate::core::outbound::storage::{MAX_ATTACHMENT_BYTES, mime_type_for, safe_display_name};
use crate::core::repo;
use crate::core::store::sql::{all, bound, first, text};
use crate::core::store::{Fired, Outcome, Store, Thrown};
use crate::core::supervisor::run_attachments::{MAX_COMMENT_ATTACHMENTS, RunFileStore};
use crate::ported::{expected, object};

/// `MAX_ATTACHMENT_BASE64_CHARS`: twenty megabytes, base64-encoded, with room for line breaks.
const MAX_ATTACHMENT_BASE64_CHARS: usize = 28_000_000;

/// `ask(method, args, fallback)` (`platform/shell.ts`): the shell's answer, or the fallback where
/// the question could not be asked.
async fn ask(machine: &Arc<dyn Machine>, method: &str, args: Value, fallback: Value) -> Value {
    machine.ask(method, args).await.unwrap_or(fallback)
}

// ── Payloads ────────────────────────────────────────────────────────

/// `{ <key>: z.string() }`.
pub fn one_string(payload: Option<&Value>, key: &str) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    match fields.get(key) {
        Some(Value::String(value)) => Ok(value.clone()),
        other => Err(vec![expected("string", other)]),
    }
}

/// `{ title: z.string().optional() }`.
pub fn pick_directory_payload(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("title") {
        None => Ok(None),
        Some(Value::String(title)) => Ok(Some(title.clone())),
        Some(other) => Err(vec![expected("string", Some(other))]),
    }
}

/// `{ name: z.string().min(1), dataBase64: z.string().max(MAX_ATTACHMENT_BASE64_CHARS) }`.
pub fn stage_payload(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let name = match fields.get("name") {
        Some(Value::String(name)) if name.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        Some(Value::String(name)) => Some(name.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let data = match fields.get("dataBase64") {
        Some(Value::String(data)) if data.encode_utf16().count() > MAX_ATTACHMENT_BASE64_CHARS => {
            issues.push(format!(
                "Too big: expected string to have <={MAX_ATTACHMENT_BASE64_CHARS} characters"
            ));
            None
        }
        Some(Value::String(data)) => Some(data.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match (name, data) {
        (Some(name), Some(data)) if issues.is_empty() => Ok((name, data)),
        _ => Err(issues),
    }
}

/// Who asked, as `ACTING_DEVICE` adds it: absent, the operator's key, or a device a door stamped.
fn acting_device(
    fields: &serde_json::Map<String, Value>,
    issues: &mut Vec<String>,
) -> Option<Acting> {
    crate::core::channels::checks::acting(fields, issues)
}

/// `{ attachmentId: z.string(), ...ACTING_DEVICE }`.
pub fn attachment_acting_payload(payload: Option<&Value>) -> Result<(String, Acting), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = match fields.get("attachmentId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let acting = acting_device(fields, &mut issues);
    match (id, acting) {
        (Some(id), Some(acting)) if issues.is_empty() => Ok((id, acting)),
        _ => Err(issues),
    }
}

/// `items:addAttachments`: `{ itemId, attachmentIds: z.array(z.string()).min(1).max(8),
/// ...ACTING_DEVICE }`.
pub struct AddAttachments {
    item_id: String,
    attachment_ids: Vec<String>,
    acting: Acting,
}

pub fn add_attachments_payload(payload: Option<&Value>) -> Result<AddAttachments, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = match fields.get("itemId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let attachment_ids = match fields.get("attachmentIds") {
        Some(Value::Array(ids)) => {
            let mut strings = Vec::new();
            let before = issues.len();
            for id in ids {
                match id {
                    Value::String(id) => strings.push(id.clone()),
                    other => issues.push(expected("string", Some(other))),
                }
            }
            if ids.is_empty() {
                issues.push("Too small: expected array to have >=1 items".into());
            } else if ids.len() > MAX_COMMENT_ATTACHMENTS {
                issues.push(format!(
                    "Too big: expected array to have <={MAX_COMMENT_ATTACHMENTS} items"
                ));
            }
            (issues.len() == before).then_some(strings)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let acting = acting_device(fields, &mut issues);
    match (item_id, attachment_ids, acting) {
        (Some(item_id), Some(attachment_ids), Some(acting)) if issues.is_empty() => {
            Ok(AddAttachments {
                item_id,
                attachment_ids,
                acting,
            })
        }
        _ => Err(issues),
    }
}

// ── The staging area ────────────────────────────────────────────────

/// `UUID_PATTERN`'s ids, the only names a staged file has.
fn assert_id(id: &str) -> Outcome<()> {
    if crate::core::supervisor::run_attachments::is_staged_id(id) {
        Ok(())
    } else {
        Err(Thrown(format!("Unknown attachment {id}.")))
    }
}

/// `decodeBase64(value)`: whitespace dropped, then held to the alphabet with its padding.
fn decode_base64(value: &str) -> Result<Vec<u8>, String> {
    let compact: String = value
        .chars()
        .filter(|c| !crate::ported::is_js_space(*c))
        .collect();
    let padding = if compact.ends_with("==") {
        2
    } else if compact.ends_with('=') {
        1
    } else {
        0
    };
    let valid = compact.len().is_multiple_of(4)
        && compact[..compact.len() - padding]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    if !valid {
        return Err("The attachment data is not valid base64.".into());
    }
    // Node's decoder is lenient past that check (a `=` inside is the end): read what it reads.
    let mut decoded = Vec::new();
    for chunk in compact.as_bytes().chunks(4) {
        let end = chunk.iter().position(|b| *b == b'=').unwrap_or(4);
        let mut quad = [b'A'; 4];
        quad[..end].copy_from_slice(&chunk[..end]);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(quad)
            .map_err(|error| error.to_string())?;
        decoded.extend_from_slice(&bytes[..end.saturating_sub(1).min(3)]);
        if end < 4 {
            break;
        }
    }
    Ok(decoded)
}

/// `writeStage(name, data)`: the bytes and their draft under `staging/`, named by a fresh id.
fn write_stage(
    store: &Store,
    files: &RunFileStore,
    name: &str,
    data: &[u8],
) -> Result<Value, String> {
    let shown = safe_display_name(name);
    if data.len() > MAX_ATTACHMENT_BYTES {
        return Err(format!(
            "{shown} is larger than the 20 MB attachment limit."
        ));
    }
    let id = store.new_id();
    let mime_type = mime_type_for(&shown, data);
    let draft = json!({
        "id": id,
        "name": shown,
        "mimeType": mime_type,
        "size": data.len(),
        "kind": if mime_type.starts_with("image/") { "image" } else { "file" },
        "stagedAt": store.now(),
    });
    let staging = files.root.join("staging");
    std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    let bin = staging.join(format!("{id}.bin"));
    write_new(&bin, data)?;
    if let Err(error) = write_new(
        &staging.join(format!("{id}.json")),
        draft.to_string().as_bytes(),
    ) {
        let _ = std::fs::remove_file(&bin);
        return Err(error);
    }
    Ok(draft)
}

/// `writeFile(path, data, { flag: "wx" })`.
fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(data).map_err(|error| error.to_string())
}

/// `AttachmentDraftSchema`'s keys: what the channel answers of a draft (`stagedAt` stripped).
fn draft_view(draft: &Value) -> Value {
    json!({
        "id": draft["id"],
        "name": draft["name"],
        "mimeType": draft["mimeType"],
        "size": draft["size"],
        "kind": draft["kind"],
    })
}

/// `discard(id)`: whether it was staged; both its files gone either way.
fn discard(files: &RunFileStore, id: &str) -> Outcome<bool> {
    assert_id(id)?;
    let staging = files.root.join("staging");
    let metadata = staging.join(format!("{id}.json"));
    let existed = metadata.exists();
    let _ = std::fs::remove_file(staging.join(format!("{id}.bin")));
    let _ = std::fs::remove_file(metadata);
    Ok(existed)
}

/// `stagePaths(paths)`: each file staged, or none of them and why.
fn stage_paths(
    store: &Store,
    files: &RunFileStore,
    paths: &[String],
) -> Result<Vec<Value>, String> {
    if paths.len() > MAX_COMMENT_ATTACHMENTS {
        return Err("A submission can contain at most 8 attachments.".into());
    }
    let mut staged: Vec<Value> = Vec::new();
    let result = (|| {
        for source in paths {
            let name = safe_display_name(source);
            let info =
                std::fs::metadata(source).map_err(|error| node_error(&error, "stat", source))?;
            if !info.is_file() {
                return Err(format!("{name} is not a file."));
            }
            if info.len() > MAX_ATTACHMENT_BYTES as u64 {
                return Err(format!("{name} is larger than the 20 MB attachment limit."));
            }
            let data = std::fs::read(source).map_err(|error| node_error(&error, "open", source))?;
            staged.push(write_stage(store, files, &name, &data)?);
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(staged),
        Err(error) => {
            for draft in &staged {
                let _ = discard(files, draft["id"].as_str().unwrap_or_default());
            }
            Err(error)
        }
    }
}

/// Node's message for a failed file call: `ENOENT: no such file or directory, stat '<path>'`.
fn node_error(error: &std::io::Error, syscall: &str, path: &str) -> String {
    let (code, words) = match error.kind() {
        std::io::ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        std::io::ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        std::io::ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        _ => return error.to_string(),
    };
    format!("{code}: {words}, {syscall} '{path}'")
}

/// `attachments:stage`: `{ attachment }`.
pub fn stage(
    store: &Store,
    files: Option<Rc<RunFileStore>>,
    name: &str,
    data: &str,
) -> Outcome<Value> {
    let files = files.ok_or_else(no_store)?;
    let bytes = decode_base64(data).map_err(Thrown)?;
    let draft = write_stage(store, &files, name, &bytes).map_err(Thrown)?;
    Ok(json!({ "attachment": draft_view(&draft) }))
}

/// `attachments:discard`: `{ discarded }`.
pub fn discard_staged(files: Option<Rc<RunFileStore>>, id: &str) -> Outcome<Value> {
    let files = files.ok_or_else(no_store)?;
    Ok(json!({ "discarded": discard(&files, id)? }))
}

fn no_store() -> Thrown {
    Thrown("this core keeps no attachment store".into())
}

/// `pickAttachmentsCommand`: the native picker's files, staged, past eight sliced and counted.
pub async fn pick(
    store: Rc<Store>,
    files: Option<Rc<RunFileStore>>,
    machine: Arc<dyn Machine>,
) -> Outcome<Value> {
    let files = files.ok_or_else(no_store)?;
    let chosen = ask(
        &machine,
        "pickFile",
        json!({
            "title": "Attach files",
            "multiple": true,
            "filters": [
                { "name": "Images and documents", "extensions": ["png", "jpg", "jpeg", "gif", "webp", "pdf", "txt", "md", "json", "csv", "log"] },
                { "name": "All files", "extensions": ["*"] },
            ],
        }),
        json!([]),
    )
    .await;
    let chosen: Vec<String> = chosen
        .as_array()
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let omitted = chosen.len().saturating_sub(MAX_COMMENT_ATTACHMENTS);
    let kept = &chosen[..chosen.len().min(MAX_COMMENT_ATTACHMENTS)];
    Ok(match stage_paths(&store, &files, kept) {
        Ok(staged) => json!({
            "attachments": staged.iter().map(draft_view).collect::<Vec<_>>(),
            "omitted": omitted,
            "problem": null,
        }),
        Err(problem) => json!({ "attachments": [], "omitted": 0, "problem": problem }),
    })
}

// ── Stored files ────────────────────────────────────────────────────

/// `getAttachment(db, id)`, or the throw a handler makes where it is gone.
fn existing(store: &Store, id: &str) -> Outcome<Value> {
    store
        .read(|connection| repo::attachments::get_attachment(connection, id))?
        .ok_or_else(|| Thrown("That attachment no longer exists.".into()))
}

/// `attachments:preview`: an image as a data URL, anything else as none.
pub fn preview(store: &Store, id: &str) -> Outcome<Value> {
    let attachment = existing(store, id)?;
    if attachment["kind"] != "image" {
        return Ok(json!({ "dataUrl": null }));
    }
    let path = attachment["path"].as_str().unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|error| Thrown(node_error(&error, "open", path)))?;
    Ok(json!({
        "dataUrl": format!(
            "data:{};base64,{}",
            attachment["mimeType"].as_str().unwrap_or_default(),
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
    }))
}

/// `attachments:open`: the file in the machine's own viewer.
pub async fn open(store: Rc<Store>, machine: Arc<dyn Machine>, id: String) -> Outcome<Value> {
    let attachment = existing(&store, &id)?;
    let problem = ask(
        &machine,
        "openPath",
        json!({ "path": attachment["path"] }),
        json!("EO's shell could not open it."),
    )
    .await;
    let problem = problem.as_str().unwrap_or_default().to_owned();
    Ok(json!({
        "opened": problem.is_empty(),
        "problem": if problem.is_empty() { Value::Null } else { json!(problem) },
    }))
}

/// `attachments:save`: a copy where the person chooses.
pub async fn save(store: Rc<Store>, machine: Arc<dyn Machine>, id: String) -> Outcome<Value> {
    let attachment = existing(&store, &id)?;
    let destination = ask(
        &machine,
        "saveFile",
        json!({ "title": "Save attachment", "defaultPath": attachment["name"] }),
        Value::Null,
    )
    .await;
    let Some(destination) = destination.as_str() else {
        return Ok(json!({ "saved": false, "problem": null }));
    };
    // `saveAttachmentTo`: the row read again, as the TypeScript reads it.
    let attachment = existing(&store, &id)?;
    let source = attachment["path"].as_str().unwrap_or_default();
    Ok(match std::fs::copy(source, destination) {
        Ok(_) => json!({ "saved": true, "problem": null }),
        Err(error) => {
            json!({ "saved": false, "problem": format!("{}, copyfile '{source}' -> '{destination}'", node_error(&error, "copyfile", source).split(", copyfile").next().unwrap_or_default()) })
        }
    })
}

/// `removeManaged(attachment)`: the stored bytes of a file EO keeps.
pub(crate) fn remove_managed(attachment: &Value) {
    if attachment["managed"] == true
        && let Some(path) = attachment["path"].as_str()
    {
        let _ = std::fs::remove_file(path);
    }
}

/// `refusedOnGroupStep(db, item, actingDeviceId, "edit") ?? refusedEditOnReplica(db, item)`: the
/// line the person is refused with, if any. A door that stamped a device is the organisation
/// server's (`served` is false on every desktop); a record's copy is judged here as the item's
/// other edits are (`item_update::refused_edit_on_replica`, EO-368).
fn refused_edit(
    store: &Store,
    channel: &str,
    item: &Value,
    acting: &Acting,
) -> Outcome<Option<String>> {
    let item_id = item["id"].as_str().unwrap_or_default();
    match acting {
        // `actingCaller(db, undefined)`: the local person, not served.
        Acting::Absent => {
            crate::core::channels::moves::local_person_id(store)?;
        }
        // Served: judged only on a step that waits on a group (`judgeOnGroupStep`), which is the
        // organisation server's to judge and not ported.
        Acting::Operator | Acting::Device(_) if !store.is_replica(Some(item_id)) => {
            if waits_on_a_group(store, item)? {
                return Err(crate::core::channels::moves::served_door(channel));
            }
        }
        Acting::Operator | Acting::Device(_) => {}
    }
    if store.is_replica(Some(item_id)) {
        return crate::core::channels::item_update::refused_edit_on_replica(store, item);
    }
    Ok(None)
}

/// `groupStepOf(db, item) !== null`: the item stands on a person's step that waits on a group
/// this database has a row for.
pub(crate) fn waits_on_a_group(store: &Store, item: &Value) -> Outcome<bool> {
    let Some(step) = crate::core::roles::reads::step_for_item(store, item)? else {
        return Ok(false);
    };
    let Some(group) = step["ownerGroupId"]
        .as_str()
        .filter(|_| step["type"] == "user")
    else {
        return Ok(false);
    };
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT id FROM groups WHERE groups.id = ?1",
            &[bound(group)],
        )?
        .is_some())
    })
}

/// `asView(attachment)`: one of the item's own files, as the item page shows it.
fn item_file_view(attachment: &Value) -> Value {
    json!({
        "id": attachment["id"],
        "itemId": attachment["itemId"],
        "commentId": null,
        "kind": attachment["kind"],
        "name": attachment["name"],
        "mimeType": attachment["mimeType"],
        "size": attachment["size"],
        "syncStatus": "local",
        "syncError": null,
    })
}

/// `addItemAttachmentsCommand`: staged files put on the item itself (EO-702).
pub fn add_item_attachments(
    store: &Store,
    files: Option<Rc<RunFileStore>>,
    input: &AddAttachments,
) -> Outcome<Value> {
    let item =
        store.read(|connection| crate::core::store::items::get_item(connection, &input.item_id))?;
    let Some(item) = item else {
        return Ok(json!({ "attachments": [], "problem": "That item no longer exists." }));
    };
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    if let Some(problem) = refused_edit(store, "items:addAttachments", &item, &input.acting)? {
        return Ok(json!({ "attachments": [], "problem": problem }));
    }
    let files = files.ok_or_else(no_store)?;
    let prepared = match files.prepare(store.now(), &input.attachment_ids) {
        Ok(prepared) => prepared,
        Err(problem) => return Ok(json!({ "attachments": [], "problem": problem })),
    };
    let ours = !store.is_replica(Some(&item_id));
    let now = store.now();
    let added = store.write(|connection| {
        let mut added = Vec::new();
        for record in &prepared {
            // `addItemAttachments`: on the item, on no comment, never yet sent anywhere.
            connection.execute(
                "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
                 VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
                rusqlite::params_from_iter([
                    crate::core::store::sql::bind(&record["id"]),
                    bound(&item_id),
                    crate::core::store::sql::bind(&record["storagePath"]),
                    crate::core::store::sql::bind(&record["name"]),
                    crate::core::store::sql::bind(&record["mimeType"]),
                    crate::core::store::sql::bind(&record["size"]),
                    crate::core::store::sql::bind(&record["managed"]),
                    crate::core::store::sql::bind(&record["createdAt"]),
                ]),
            )?;
        }
        if ours {
            for record in &prepared {
                crate::core::store::comments::queue_attachment_upload(store, connection, now, &record["id"])?;
            }
        }
        for record in &prepared {
            let id = record["id"].as_str().unwrap_or_default();
            if let Some(view) = repo::attachments::get_attachment(connection, id)? {
                added.push(view);
            }
        }
        Ok(added)
    });
    let added = match added {
        Ok(added) => added,
        Err(error) => {
            files.rollback(&prepared);
            return Err(error);
        }
    };
    store.fire([Fired::ItemAttachmentsAdded {
        item_id: item_id.clone(),
        attachments: added.clone(),
    }]);
    files.finish(&prepared);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(
        json!({ "attachments": added.iter().map(item_file_view).collect::<Vec<_>>(), "problem": null }),
    )
}

/// `removeItemAttachmentCommand`: one of the item's own files taken off it, the row before the
/// bytes.
pub fn remove_item_attachment(store: &Store, id: &str, acting: &Acting) -> Outcome<Value> {
    let Some(existing) =
        store.read(|connection| repo::attachments::get_attachment(connection, id))?
    else {
        return Ok(json!({ "removed": false, "problem": null }));
    };
    if !existing["commentId"].is_null() {
        return Ok(json!({
            "removed": false,
            "problem": format!("{} is on a comment, and goes only with that comment.", existing["name"].as_str().unwrap_or_default()),
        }));
    }
    let item_id = existing["itemId"].as_str().unwrap_or_default().to_owned();
    let item =
        store.read(|connection| crate::core::store::items::get_item(connection, &item_id))?;
    if let Some(item) = &item
        && let Some(problem) = refused_edit(store, "items:removeAttachment", item, acting)?
    {
        return Ok(json!({ "removed": false, "problem": problem }));
    }
    let tell_jira = !store.is_replica(Some(&item_id));
    let now = store.now();
    let new_id = || store.new_id();
    let removed = store.write(|connection| {
        let Some(record) = repo::attachments::get_attachment(connection, id)? else {
            return Ok(None);
        };
        if !record["commentId"].is_null() {
            return Ok(None);
        }
        repo::attachments::remove_item_file(connection, &record, tell_jira, &new_id, now)?;
        Ok(Some(record))
    })?;
    let Some(removed) = removed else {
        return Ok(json!({ "removed": false, "problem": null }));
    };
    store.fire([Fired::ItemAttachmentRemoved {
        attachment: removed.clone(),
    }]);
    remove_managed(&removed);
    store.push("items:changed", json!({ "itemId": removed["itemId"] }));
    Ok(json!({ "removed": true, "problem": null }))
}

/// `deleteAttachmentCommand`: an item's own file the item page's way, a comment's file outright.
pub fn delete_attachment(store: &Store, id: &str, acting: &Acting) -> Outcome<Value> {
    let held = store.read(|connection| repo::attachments::get_attachment(connection, id))?;
    if held
        .as_ref()
        .is_some_and(|held| held["commentId"].is_null())
    {
        let answer = remove_item_attachment(store, id, acting)?;
        return Ok(json!({ "deleted": answer["removed"], "problem": answer["problem"] }));
    }
    let now = store.now();
    let new_id = || store.new_id();
    let deleted = store.write(|connection| {
        let Some(record) = repo::attachments::get_attachment(connection, id)? else {
            return Ok(None);
        };
        repo::attachments::delete_attachments_by_id(connection, &new_id, now, &[json!(id)])?;
        Ok(Some(record))
    })?;
    let Some(deleted) = deleted else {
        return Ok(json!({ "deleted": false, "problem": null }));
    };
    remove_managed(&deleted);
    store.push("items:changed", json!({ "itemId": deleted["itemId"] }));
    Ok(json!({ "deleted": true, "problem": null }))
}

// ── Dialogs and windows ─────────────────────────────────────────────

/// `dialog:pickDirectory`: `{ path }`, null where the person cancelled.
pub async fn pick_directory(machine: Arc<dyn Machine>, title: Option<String>) -> Outcome<Value> {
    let title = title.unwrap_or_else(|| "Choose a folder".to_owned());
    let path = ask(
        &machine,
        "pickDirectory",
        json!({ "title": title }),
        Value::Null,
    )
    .await;
    Ok(json!({ "path": if path.is_string() { path } else { Value::Null } }))
}

/// `openDebugWindow(db, platform)`: only while debug mode is on (EO-392).
pub fn debug_window(store: &Store, machine: &Arc<dyn Machine>) -> Outcome<Value> {
    let on = store
        .read(|connection| crate::ported::store::setting_in(connection, "engine.debugMode"))?;
    if on != Some(Value::Bool(true)) {
        return Ok(json!({ "opened": false }));
    }
    machine.perform("openDebug", json!({}));
    Ok(json!({ "opened": true }))
}

/// `exportItemOutput(db, platform, { itemId })`: the current output, read before the dialog opens,
/// written where the person chooses.
pub async fn export_output(
    store: Rc<Store>,
    machine: Arc<dyn Machine>,
    item_id: String,
) -> Outcome<Value> {
    let found = store.read(|connection| {
        let Some(key) = first(connection, "SELECT key FROM items WHERE items.id = ?1", &[bound(&item_id)])? else {
            return Ok(None);
        };
        let body = all(
            connection,
            "SELECT comments.body FROM comments WHERE (comments.item_id = ?1 AND comments.kind = 'output') ORDER BY comments.created_at DESC, comments.id DESC LIMIT 1",
            &[bound(&item_id)],
        )?
        .into_iter()
        .next()
        .map(|row| text(&row[0]).unwrap_or_default());
        Ok(Some((text(&key[0]).unwrap_or_default(), body)))
    })?;
    let Some((key, body)) = found else {
        return Ok(
            json!({ "saved": false, "path": null, "problem": "That ticket no longer exists." }),
        );
    };
    let Some(body) = body else {
        return Ok(
            json!({ "saved": false, "path": null, "problem": "This ticket has not produced anything to export." }),
        );
    };
    let destination = ask(
        &machine,
        "saveFile",
        json!({
            "title": "Export output",
            "defaultPath": format!("{key}.md"),
            "filters": [
                { "name": "Markdown", "extensions": ["md"] },
                { "name": "Text", "extensions": ["txt"] },
            ],
        }),
        Value::Null,
    )
    .await;
    let Some(destination) = destination.as_str() else {
        return Ok(json!({ "saved": false, "path": null, "problem": null }));
    };
    Ok(match std::fs::write(PathBuf::from(destination), body) {
        Ok(()) => json!({ "saved": true, "path": destination, "problem": null }),
        Err(error) => {
            json!({ "saved": false, "path": null, "problem": node_error(&error, "open", destination) })
        }
    })
}
