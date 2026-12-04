//! `supervisor/runAttachments.ts` (EO-412, EO-543): files an agent attaches to its own item while
//! it is still working, through `attachment_add` over the write bridge.
//!
//! Every path is checked against the directory the run works in, the bytes copied into EO's
//! attachment store (`<userData>/attachments/files/<id><ext>`, as `AttachmentStorage` keeps
//! them), and the one comment they hang on posted — or nothing at all, and the reason, which is
//! what the tool tells the agent. **All or nothing**: one refused path refuses the call, and a
//! file stored for a comment that could not be posted is taken back.
//!
//! The TypeScript queues the calls of one run behind each other, because its checks and copies
//! are asynchronous and two calls let through together would read the same count. Here the whole
//! call is synchronous on the core's one thread, so no two calls of a run can interleave.
//!
//! Departure: the file is opened without `O_NOFOLLOW` (it has no portable spelling without a new
//! dependency). What was opened is held to the directory by where the descriptor's file really is
//! (`/proc/self/fd`, on Linux) and, elsewhere, by device and inode against the path walked again
//! — so a link put in a checked file's place is still refused unless it leads to a regular file
//! inside the directory.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::folder_kind::{media_type_for, resolve_within};
use crate::core::mcp::write_bridge::refused;
use crate::core::outbound::storage::{
    MAX_ATTACHMENT_BYTES, mime_type_for, safe_display_name, stored_extension,
};
use crate::core::store::{Outcome, Store, comments};
use crate::ported::{expected, received};

/// `MAX_ATTACHMENT_ADD_PATHS`.
pub const MAX_ATTACHMENT_ADD_PATHS: usize = 8;
/// `MAX_COMMENT_ATTACHMENTS` (`MAX_ATTACHMENT_COUNT`): the files one comment may carry.
pub const MAX_COMMENT_ATTACHMENTS: usize = 8;
/// `MAX_RUN_ATTACHMENTS`.
pub const MAX_RUN_ATTACHMENTS: usize = 16;

#[cfg(windows)]
const SEP: char = '\\';
#[cfg(not(windows))]
const SEP: char = '/';

/// `checkRunFile(directory, path)`: the file's absolute path, or why it may not be attached.
pub fn check_run_file(directory: &str, path: &str) -> Result<String, String> {
    let base = resolve_within(directory, ".").unwrap_or_else(|| directory.to_owned());
    let Some(target) = resolve_within(&base, path) else {
        return Err(format!(
            "\"{path}\" is outside the directory this run works in."
        ));
    };
    if target == base {
        return Err(format!(
            "\"{path}\" is a directory; only regular files can be attached."
        ));
    }
    let parts: Vec<&str> = target[base.len() + 1..].split(SEP).collect();
    let mut current = PathBuf::from(&base);
    for (index, part) in parts.iter().enumerate() {
        current.push(part);
        let Ok(info) = std::fs::symlink_metadata(&current) else {
            return Err(format!("\"{path}\" does not exist."));
        };
        if info.file_type().is_symlink() {
            return Err(format!(
                "\"{path}\" is a symbolic link, or is reached through one; EO does not follow links."
            ));
        }
        if index < parts.len() - 1 {
            if !info.is_dir() {
                return Err(format!("\"{path}\" does not exist."));
            }
            continue;
        }
        if info.is_dir() {
            return Err(format!(
                "\"{path}\" is a directory; only regular files can be attached."
            ));
        }
        if !info.is_file() {
            return Err(format!("\"{path}\" is not a regular file."));
        }
        if info.len() > MAX_ATTACHMENT_BYTES as u64 {
            return Err(format!(
                "\"{path}\" is larger than the 20 MB attachment limit."
            ));
        }
        return Ok(target);
    }
    Err(format!("\"{path}\" does not exist."))
}

/// `readRunFile(directory, path)`: the bytes, read so that what was checked is what is read
/// (EO-414): opened once, every question asked of the descriptor, the read stopped one byte past
/// the limit.
pub fn read_run_file(directory: &str, path: &str) -> Result<Vec<u8>, String> {
    let base = resolve_within(directory, ".").unwrap_or_else(|| directory.to_owned());
    let Some(target) = resolve_within(&base, path) else {
        return Err(format!(
            "\"{path}\" is outside the directory this run works in."
        ));
    };
    let changed = format!("\"{path}\" changed while EO was reading it, so it was not attached.");
    let Ok(mut file) = std::fs::File::open(&target) else {
        return Err(changed);
    };
    let Ok(opened) = file.metadata() else {
        return Err(changed);
    };
    if !opened.is_file() {
        return Err(changed);
    }
    if !opened_inside(&base, path, &target, &file, &opened)? {
        return Err(changed);
    }
    let mut data = Vec::new();
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        let Ok(read) = file.read(&mut chunk) else {
            return Err(changed);
        };
        if read == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..read]);
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "\"{path}\" is larger than the 20 MB attachment limit."
            ));
        }
    }
    Ok(data)
}

/// Whether the opened file is inside the directory: by where the descriptor's file is where the
/// system says (`/proc/self/fd`), else by the path walked again naming the same file.
fn opened_inside(
    base: &str,
    path: &str,
    target: &str,
    file: &std::fs::File,
    opened: &std::fs::Metadata,
) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::io::AsRawFd;
        if let Ok(where_) = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())) {
            let Ok(real_base) = std::fs::canonicalize(base) else {
                return Ok(false);
            };
            return Ok(where_.starts_with(&real_base) && where_ != real_base);
        }
    }
    let _ = file;
    check_run_file(base, path)?;
    let Ok(named) = std::fs::symlink_metadata(target) else {
        return Ok(false);
    };
    Ok(named.is_file() && same_file(&named, opened))
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// `AttachmentAddArgsSchema.safeParse(args)` (`z.strictObject({ paths: z.array(z.string().min(1))
/// .min(1).max(8), caption: z.string().optional() })`): the paths and caption, or zod 4's issues.
pub fn attachment_add_args(args: &Value) -> Result<(Vec<String>, Option<String>), Vec<String>> {
    let Value::Object(fields) = args else {
        return Err(vec![expected("object", Some(args))]);
    };
    let mut issues = Vec::new();
    let mut paths = Vec::new();
    match fields.get("paths") {
        Some(Value::Array(entries)) => {
            for entry in entries {
                match entry {
                    Value::String(path) if path.encode_utf16().count() >= 1 => {
                        paths.push(path.clone());
                    }
                    Value::String(_) => {
                        issues.push("Too small: expected string to have >=1 characters".to_owned())
                    }
                    other => issues.push(expected("string", Some(other))),
                }
            }
            if entries.is_empty() {
                issues.push("Too small: expected array to have >=1 items".to_owned());
            }
            if entries.len() > MAX_ATTACHMENT_ADD_PATHS {
                issues.push(format!(
                    "Too big: expected array to have <={MAX_ATTACHMENT_ADD_PATHS} items"
                ));
            }
        }
        other => issues.push(format!(
            "Invalid input: expected array, received {}",
            received(other)
        )),
    }
    let caption = match fields.get("caption") {
        None => None,
        Some(Value::String(caption)) => Some(caption.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let unknown: Vec<String> = fields
        .keys()
        .filter(|key| !matches!(key.as_str(), "paths" | "caption"))
        .map(|key| format!("\"{key}\""))
        .collect();
    match unknown.len() {
        0 => {}
        1 => issues.push(format!("Unrecognized key: {}", unknown[0])),
        _ => issues.push(format!("Unrecognized keys: {}", unknown.join(", "))),
    }
    if issues.is_empty() {
        Ok((paths, caption))
    } else {
        Err(issues)
    }
}

/// `AttachmentStorage.storeImported({ name, mimeType?, data })` and `rollback(records)`, on
/// `<userData>/attachments`.
pub struct RunFileStore {
    pub root: PathBuf,
}

impl RunFileStore {
    /// The record of a file stored, or nothing left behind.
    pub fn store_imported(
        &self,
        store: &Store,
        name: &str,
        mime_type: Option<&str>,
        data: &[u8],
    ) -> Result<Value, String> {
        let shown = safe_display_name(name);
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "{shown} is larger than the 20 MB attachment limit."
            ));
        }
        let id = store.new_id();
        let mime_type = match mime_type.map(crate::ported::js_trim) {
            Some(given) if !given.is_empty() => given.to_owned(),
            _ => mime_type_for(&shown, data),
        };
        let files = self.root.join("files");
        let path = files.join(format!("{id}{}", stored_extension(&shown)));
        let partial = PathBuf::from(format!("{}.part", path.to_string_lossy()));
        let written = (|| -> Result<u64, String> {
            use std::io::Write;
            std::fs::create_dir_all(&files).map_err(|error| error.to_string())?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&partial)
                .map_err(|error| error.to_string())?;
            file.write_all(data).map_err(|error| error.to_string())?;
            drop(file);
            let size = std::fs::metadata(&partial)
                .map_err(|error| error.to_string())?
                .len();
            if usize::try_from(size).ok() != Some(data.len()) {
                return Err(format!("{shown} failed attachment validation."));
            }
            std::fs::rename(&partial, &path).map_err(|error| error.to_string())?;
            Ok(size)
        })();
        match written {
            Ok(size) => Ok(json!({
                "id": id,
                "storagePath": path.to_string_lossy(),
                "name": shown,
                "mimeType": mime_type,
                "size": size,
                "managed": true,
                "createdAt": store.now(),
            })),
            Err(error) => {
                let _ = std::fs::remove_file(&partial);
                let _ = std::fs::remove_file(&path);
                Err(error)
            }
        }
    }

    /// `prepare(ids)`: each file a person staged (`attachments:stage`, `<root>/staging/<id>.bin`
    /// and its `.json`) copied into the store as the record a comment carries (W8 C3, for
    /// `comments:post`), or nothing left behind and what `prepare` throws.
    pub fn prepare(&self, now: i64, ids: &[String]) -> Result<Vec<Value>, String> {
        if ids.len() > MAX_COMMENT_ATTACHMENTS {
            return Err("A submission can contain at most 8 attachments.".into());
        }
        if ids
            .iter()
            .enumerate()
            .any(|(at, id)| ids[..at].contains(id))
        {
            return Err("The same attachment cannot be submitted twice.".into());
        }
        let files = self.root.join("files");
        std::fs::create_dir_all(&files).map_err(|error| error.to_string())?;
        let mut prepared: Vec<Value> = Vec::new();
        for id in ids {
            match self.prepare_one(now, &files, id) {
                Ok(record) => prepared.push(record),
                Err(error) => {
                    self.rollback(&prepared);
                    return Err(error);
                }
            }
        }
        Ok(prepared)
    }

    fn prepare_one(&self, now: i64, files: &Path, id: &str) -> Result<Value, String> {
        if !is_staged_id(id) {
            return Err(format!("Unknown attachment {id}."));
        }
        let staging = self.root.join("staging");
        let no_longer = || format!("Attachment {id} is no longer staged.");
        let text =
            std::fs::read_to_string(staging.join(format!("{id}.json"))).map_err(|_| no_longer())?;
        let metadata: Value = serde_json::from_str(&text).map_err(|_| no_longer())?;
        let invalid = || format!("Attachment {id} has invalid staged metadata.");
        let fields = metadata.as_object().ok_or_else(invalid)?;
        let (Some(name), Some(mime_type), Some(size)) = (
            fields.get("name").and_then(Value::as_str),
            fields.get("mimeType").and_then(Value::as_str),
            fields.get("size").and_then(Value::as_f64),
        ) else {
            return Err(invalid());
        };
        if fields.get("id").and_then(Value::as_str) != Some(id) {
            return Err(invalid());
        }
        let source = staging.join(format!("{id}.bin"));
        let info = std::fs::metadata(&source).map_err(|error| error.to_string())?;
        let length = info.len();
        if !info.is_file() || length as f64 != size || length > MAX_ATTACHMENT_BYTES as u64 {
            return Err(format!("{name} failed attachment validation."));
        }
        let path = files.join(format!("{id}{}", stored_extension(name)));
        // `copyFile(…, COPYFILE_EXCL)`: never over a file already there.
        let copied = (|| -> std::io::Result<()> {
            let mut from = std::fs::File::open(&source)?;
            let mut to = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            std::io::copy(&mut from, &mut to)?;
            Ok(())
        })();
        copied.map_err(|error| error.to_string())?;
        Ok(json!({
            "id": id,
            "storagePath": path.to_string_lossy(),
            "name": name,
            "mimeType": mime_type,
            "size": length,
            "managed": true,
            "createdAt": now,
        }))
    }

    /// `finish(records)`: what was staged for the records a posted comment now carries, cleared.
    pub fn finish(&self, records: &[Value]) {
        let staging = self.root.join("staging");
        for record in records {
            if let Some(id) = record.get("id").and_then(Value::as_str) {
                let _ = std::fs::remove_file(staging.join(format!("{id}.bin")));
                let _ = std::fs::remove_file(staging.join(format!("{id}.json")));
            }
        }
    }

    /// `rollback(records)`: the files stored for a comment that was never posted.
    pub fn rollback(&self, records: &[Value]) {
        for record in records {
            if let Some(path) = record.get("storagePath").and_then(Value::as_str) {
                let _ = std::fs::remove_file(Path::new(path));
            }
        }
    }
}

/// `UUID_PATTERN` (`attachments/storage.ts`): a version 7 UUID, the only kind a staged file is
/// named by, in either case.
pub fn is_staged_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            14 => *byte == b'7',
            19 => matches!(byte.to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b'),
            _ => byte.is_ascii_hexdigit(),
        })
}

/// `countAttachmentsForRun(db, runId)`.
fn count_attachments_for_run(store: &Store, run_id: &str) -> Outcome<usize> {
    store.read(|connection| {
        connection.query_row(
            "SELECT count(*) FROM attachments INNER JOIN comments ON comments.id = attachments.comment_id WHERE comments.run_id = ?1",
            [run_id],
            |row| row.get::<_, i64>(0).map(|count| usize::try_from(count).unwrap_or(0)),
        )
    })
}

/// What one `attachment_add` call is made with (`AttachRunFilesInput`).
pub struct AttachRunFiles<'a> {
    pub store: &'a Store,
    /// Absent on an installation with nowhere to keep a file.
    pub files: Option<&'a RunFileStore>,
    pub item_id: &'a str,
    pub run_id: &'a str,
    pub agent_id: &'a str,
    /// `runs.cwd`, or `None` for a run with no workspace directory.
    pub directory: Option<&'a str>,
    pub args: &'a Value,
}

/// `attachRunFiles(input)`: one comment with the files on it, or nothing and the reason.
pub fn attach_run_files(input: &AttachRunFiles<'_>) -> Outcome<Value> {
    let Some(directory) = input.directory else {
        return Ok(refused(
            "TOOL_DISABLED",
            "This run has no workspace directory to attach files from, so nothing was attached.",
        ));
    };
    if let Some(Value::Array(paths)) = input.args.get("paths")
        && input.args.is_object()
        && paths.len() > MAX_ATTACHMENT_ADD_PATHS
        && paths.iter().all(Value::is_string)
    {
        let over: Vec<String> = paths[MAX_ATTACHMENT_ADD_PATHS..]
            .iter()
            .enumerate()
            .map(|(index, path)| {
                format!(
                    "\"{}\" is path {} of this call; a call may attach at most {MAX_ATTACHMENT_ADD_PATHS} files.",
                    path.as_str().unwrap_or_default(),
                    MAX_ATTACHMENT_ADD_PATHS + index + 1
                )
            })
            .collect();
        return Ok(refused(
            "ATTACHMENT_REFUSED",
            format!("Nothing was attached. {}", over.join(" ")),
        ));
    }
    let (paths, caption) = match attachment_add_args(input.args) {
        Ok(parsed) => parsed,
        Err(issues) => {
            return Ok(refused(
                "INVALID_ARGUMENT",
                format!(
                    "Nothing was attached: attachment_add takes `paths`, a list of one to {MAX_ATTACHMENT_ADD_PATHS} file paths, and an optional `caption`, and nothing else ({}).",
                    issues.join("; ")
                ),
            ));
        }
    };
    let Some(files) = input.files else {
        return Ok(refused(
            "ATTACHMENT_REFUSED",
            "Nothing was attached: this installation has nowhere to keep a file.",
        ));
    };

    let mut reasons = Vec::new();
    let already = count_attachments_for_run(input.store, input.run_id)?;
    for (index, path) in paths.iter().enumerate() {
        let position = already + index + 1;
        if position > MAX_RUN_ATTACHMENTS {
            reasons.push(format!(
                "\"{path}\" would be file {position} attached by this run; a run may attach at most {MAX_RUN_ATTACHMENTS}."
            ));
        }
        if let Err(reason) = check_run_file(directory, path) {
            reasons.push(reason);
        }
    }
    if !reasons.is_empty() {
        return Ok(refused(
            "ATTACHMENT_REFUSED",
            format!("Nothing was attached. {}", reasons.join(" ")),
        ));
    }

    let mut records: Vec<Value> = Vec::new();
    for path in &paths {
        let data = match read_run_file(directory, path) {
            Ok(data) => data,
            Err(reason) => {
                files.rollback(&records);
                return Ok(refused(
                    "ATTACHMENT_REFUSED",
                    format!("Nothing was attached. {reason}"),
                ));
            }
        };
        let media_type = media_type_for(path);
        let given = (media_type != "application/octet-stream").then_some(media_type);
        match files.store_imported(input.store, path, given, &data) {
            Ok(record) => records.push(record),
            Err(error) => {
                files.rollback(&records);
                return Ok(refused(
                    "ATTACHMENT_REFUSED",
                    format!("Nothing was attached. \"{path}\" could not be stored: {error}"),
                ));
            }
        }
    }

    let comment = comments::post_comment(
        input.store,
        &json!({
            "itemId": input.item_id,
            "runId": input.run_id,
            "author": { "type": "agent", "agentId": input.agent_id },
            "kind": "note",
            "body": caption.unwrap_or_default(),
            "attachmentRecords": records,
            "parseBodyMentions": false,
        }),
    );
    let comment = match comment {
        Ok(comment) => comment,
        Err(error) => {
            files.rollback(&records);
            return Ok(refused(
                "ATTACHMENT_REFUSED",
                format!(
                    "Nothing was attached: EO could not post the comment they would hang on ({error})."
                ),
            ));
        }
    };
    let attached = comment["attachments"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let lines: Vec<String> = attached
        .iter()
        .map(|attachment| {
            format!(
                "- {} — attachment {}",
                attachment["name"].as_str().unwrap_or_default(),
                attachment["id"].as_str().unwrap_or_default()
            )
        })
        .collect();
    let which = if attached.len() == 1 {
        "this file".to_owned()
    } else {
        format!("these {} files", attached.len())
    };
    let mut data = Map::new();
    data.insert("commentId".into(), comment["id"].clone());
    data.insert(
        "attached".into(),
        Value::Array(
            attached
                .iter()
                .map(|attachment| json!({ "attachmentId": attachment["id"], "name": attachment["name"] }))
                .collect(),
        ),
    );
    Ok(json!({
        "ok": true,
        "text": format!(
            "EO attached {which} to the ticket in one comment ({}):\n{}",
            comment["id"].as_str().unwrap_or_default(),
            lines.join("\n")
        ),
        "data": data,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_held_to_the_directory_and_to_plain_files() {
        let directory = std::env::temp_dir().join(format!("eo-s6-attach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join("logs")).expect("made");
        std::fs::write(directory.join("logs/out.txt"), b"hello").expect("written");
        let root = directory.to_string_lossy().into_owned();
        assert!(check_run_file(&root, "logs/out.txt").is_ok());
        assert_eq!(
            check_run_file(&root, "../x"),
            Err("\"../x\" is outside the directory this run works in.".into())
        );
        assert_eq!(
            check_run_file(&root, "logs"),
            Err("\"logs\" is a directory; only regular files can be attached.".into())
        );
        assert_eq!(
            check_run_file(&root, "missing.txt"),
            Err("\"missing.txt\" does not exist.".into())
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(directory.join("logs/out.txt"), directory.join("link"))
                .expect("linked");
            assert_eq!(
                check_run_file(&root, "link"),
                Err("\"link\" is a symbolic link, or is reached through one; EO does not follow links.".into())
            );
        }
        assert_eq!(read_run_file(&root, "logs/out.txt"), Ok(b"hello".to_vec()));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_arguments_are_read_as_zod_reads_them() {
        assert_eq!(
            attachment_add_args(&json!({ "paths": ["a.txt"], "caption": "c" })),
            Ok((vec!["a.txt".to_owned()], Some("c".to_owned())))
        );
        assert_eq!(
            attachment_add_args(&json!({ "paths": [], "x": 1 })),
            Err(vec![
                "Too small: expected array to have >=1 items".to_owned(),
                "Unrecognized key: \"x\"".to_owned()
            ])
        );
    }
}
