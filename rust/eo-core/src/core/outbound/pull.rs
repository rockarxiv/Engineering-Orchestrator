//! The Jira pull (`packs/developer/jira/pullSchedule.ts`, `pull.ts`, `attachments.ts`), in the
//! core: what was written in Jira — comments, the issue's summary and description, its files —
//! brought onto the items that mirror it.
//!
//! At its start and every minute a tick asks two questions, as `startJiraPull` does: are items
//! waiting for their first read since a key was attached (the `pullPending` marker), and is the
//! sweep due (`jira.pullMinutes`, five unless set, `null` for off)? Pending items are read by
//! name first; then every connected project's issues updated in the window are read. A kick
//! (`core.jira.kick`, where the backend's `requestJiraPullDrain` would have kicked its own
//! schedule) ticks now, unless a tick is in flight.
//!
//! Every write is preceded by `stillMirrors`, because everything between two writes is a network
//! round trip and the backend's write handlers run in the gaps. Each write is one `BEGIN
//! IMMEDIATE` transaction, its announcements made once it commits: `commentPosted` (and the
//! mentions a pulled comment settled) for a comment, `itemAttachmentsChanged` for a file put on or
//! taken off an item. Whether this desktop is a replica is asked of the backend (`ask
//! isReplica`), which holds it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::client::{self, Http, Issue};
use super::drain::{self, Bound, Credentials, Owed};
use crate::ported::store::Store;
use crate::ported::write::Writer;

/// `MAX_ATTACHMENT_BYTES`.
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

/// `JIRA_PULL_MINUTES_KEY`.
const PULL_MINUTES_KEY: &str = "jira.pullMinutes";

/// `DEFAULT_JIRA_PULL_MINUTES`.
const DEFAULT_PULL_MINUTES: f64 = 5.0;

/// `PullResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pulled {
    pub comments: usize,
    pub edits: usize,
    pub attachments: usize,
    pub skipped: usize,
    pub problem: Option<String>,
}

impl Pulled {
    fn problem(problem: String) -> Self {
        Self {
            problem: Some(problem),
            ..Self::default()
        }
    }
}

/// `combine(results)`: the counts summed, each problem once, in order.
pub fn combine(results: Vec<Pulled>) -> Pulled {
    let mut problems: Vec<String> = Vec::new();
    let mut total = Pulled::default();
    for result in results {
        total.comments += result.comments;
        total.edits += result.edits;
        total.attachments += result.attachments;
        total.skipped += result.skipped;
        if let Some(problem) = result.problem
            && !problems.contains(&problem)
        {
            problems.push(problem);
        }
    }
    total.problem = (!problems.is_empty()).then(|| problems.join("\n"));
    total
}

/// The `jira` extension, whole (`JiraItemStateSchema`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JiraState {
    pub key: Option<String>,
    pub id: Option<String>,
    pub sync: bool,
    pub pull_pending: bool,
}

impl JiraState {
    const DEFAULT: Self = Self {
        key: None,
        id: None,
        sync: true,
        pull_pending: false,
    };

    /// `readJiraState`: the schema's answer, or every default where it refuses the row.
    pub fn read(data: Option<&str>) -> Self {
        let Some(Value::Object(fields)) = data.and_then(|data| serde_json::from_str(data).ok())
        else {
            return Self::DEFAULT;
        };
        let nullable = |key: &str| match fields.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            Some(_) => None,
        };
        let flag = |key: &str, default: bool| match fields.get(key) {
            None => Some(default),
            Some(Value::Bool(flag)) => Some(*flag),
            Some(_) => None,
        };
        match (
            nullable("key"),
            nullable("id"),
            flag("sync", true),
            flag("pullPending", false),
        ) {
            (Some(key), Some(id), Some(sync), Some(pull_pending)) => Self {
                key,
                id,
                sync,
                pull_pending,
            },
            _ => Self::DEFAULT,
        }
    }
}

/// What the pull reads of an item (`Item`, hydrated): enough to ask Jira about it and to say what
/// changed.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub key: String,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub body: Option<String>,
    pub spec: Value,
    pub jira: JiraState,
}

const ITEM_COLUMNS: &str =
    "items.id, items.key, items.project_id, items.parent_id, items.title, items.body, items.spec";

fn read_items(
    connection: &rusqlite::Connection,
    sql: &str,
    parameters: &[&dyn rusqlite::ToSql],
) -> rusqlite::Result<Vec<Item>> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(parameters, |row| {
        let spec: Option<String> = row.get(6)?;
        Ok(Item {
            id: row.get(0)?,
            key: row.get(1)?,
            project_id: row.get(2)?,
            parent_id: row.get(3)?,
            title: row.get(4)?,
            body: row.get(5)?,
            spec: spec
                .and_then(|spec| serde_json::from_str(&spec).ok())
                .unwrap_or(Value::Null),
            jira: JiraState::DEFAULT,
        })
    })?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for item in &mut items {
        item.jira = jira_state(connection, &item.id)?;
    }
    Ok(items)
}

/// `jiraStateFor(db, itemId)`.
pub fn jira_state(connection: &rusqlite::Connection, item_id: &str) -> rusqlite::Result<JiraState> {
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM item_extensions WHERE (item_id = ?1 AND extension = 'jira')",
            [item_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(JiraState::read(data.as_deref()))
}

/// `getItem(db, id)`.
fn get_item(connection: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Item>> {
    Ok(read_items(
        connection,
        &format!("SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1"),
        &[&id],
    )?
    .into_iter()
    .next())
}

/// `listItemsIncludingArchived(db)`: every item with a type, in the order SQLite gives them.
fn list_items(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<Item>> {
    read_items(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id"
        ),
        &[],
    )
}

/// `listJiraPullPending(db)`: the items marked for their first read, oldest first.
fn list_pull_pending(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<Item>> {
    read_items(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             INNER JOIN item_extensions ON (item_extensions.item_id = items.id AND item_extensions.extension = 'jira') \
             WHERE json_extract(item_extensions.data, '$.pullPending') = 1 ORDER BY items.created_at"
        ),
        &[],
    )
}

/// `hasJiraPullPending(db)`.
fn has_pull_pending(connection: &rusqlite::Connection) -> rusqlite::Result<bool> {
    Ok(connection
        .query_row(
            "SELECT item_id FROM item_extensions WHERE (extension = 'jira' AND json_extract(data, '$.pullPending') = 1) LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// A project and its parsed Jira binding.
type ProjectBinding = (String, Map<String, Value>);

/// `listJiraBindings(db)`, oldest first: each project and its parsed binding.
fn list_bindings(connection: &rusqlite::Connection) -> Result<Vec<ProjectBinding>, String> {
    let rows = (|| -> rusqlite::Result<Vec<(String, Sql)>> {
        let mut statement = connection.prepare(
            "SELECT project_id, config FROM connector_bindings WHERE connector = 'jira' ORDER BY created_at ASC",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    })()
    .map_err(|error| error.to_string())?;
    rows.into_iter()
        .map(|(project, config)| Ok((project, drain::parse_binding(&config)?)))
        .collect()
}

/// `getJiraBinding` then `isJiraConnected`.
fn is_connected(connection: &rusqlite::Connection, project_id: &str) -> Result<bool, String> {
    let config: Option<Sql> = connection
        .query_row(
            "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
            [project_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    match config {
        None => Ok(false),
        Some(config) => Ok(drain::is_bound(&drain::parse_binding(&config)?)),
    }
}

/// `jiraProjectOf(key)`: `key.slice(0, key.indexOf("-"))`, which with no hyphen is all but the
/// last character.
pub(super) fn jira_project_of(key: &str) -> String {
    match key.find('-') {
        Some(at) => key[..at].to_owned(),
        None => {
            let units: Vec<u16> = key.encode_utf16().collect();
            String::from_utf16_lossy(&units[..units.len().saturating_sub(1)])
        }
    }
}

/// `askableProjectId(db, item)`: its project, or the connected binding mirroring its key's.
fn askable_project_id(
    connection: &rusqlite::Connection,
    item: &Item,
) -> Result<Option<String>, String> {
    if let Some(project) = &item.project_id {
        return Ok(Some(project.clone()));
    }
    let Some(key) = &item.jira.key else {
        return Ok(None);
    };
    let wanted = jira_project_of(key);
    Ok(list_bindings(connection)?
        .into_iter()
        .find(|(_, binding)| {
            drain::is_bound(binding)
                && binding.get("projectKey").and_then(Value::as_str) == Some(wanted.as_str())
        })
        .map(|(project, _)| project))
}

/// `acceptanceCriteriaOf(item)`: the conventional field's non-blank strings.
fn acceptance_criteria_of(spec: &Value) -> Vec<String> {
    spec.get("acceptance_criteria")
        .and_then(Value::as_array)
        .map(|raw| {
            raw.iter()
                .filter_map(Value::as_str)
                .filter(|entry| !crate::ported::js_trim(entry).is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// One attachment row, as `toRecord` reads it.
#[derive(Debug, Clone)]
struct AttachmentRow {
    id: String,
    item_id: String,
    comment_id: Option<String>,
    path: String,
    name: String,
    mime_type: String,
    size: i64,
    managed: bool,
    jira_attachment_id: Option<String>,
    jira_sync_error: Option<String>,
    created_at: i64,
}

impl AttachmentRow {
    /// What `itemAttachmentsChanged` carries of a file that is gone.
    fn removed(&self) -> Value {
        json!({
            "id": self.id,
            "itemId": self.item_id,
            "commentId": self.comment_id,
            "path": self.path,
            "name": self.name,
            "mimeType": self.mime_type,
            "size": self.size,
            "managed": self.managed,
            "jiraAttachmentId": self.jira_attachment_id,
            "jiraSyncError": self.jira_sync_error,
            "createdAt": self.created_at,
        })
    }
}

const ATTACHMENT_COLUMNS: &str = "attachments.id, attachments.item_id, attachments.comment_id, attachments.storage_path, attachments.name, attachments.mime_type, attachments.size, attachments.managed, jira_attachment_links.jira_attachment_id, attachments.jira_sync_error, attachments.created_at";
const ATTACHMENT_FROM: &str = "attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id";

fn attachment_rows(
    connection: &rusqlite::Connection,
    filter: &str,
    parameters: &[&dyn rusqlite::ToSql],
) -> rusqlite::Result<Vec<AttachmentRow>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM {ATTACHMENT_FROM} WHERE {filter}"
    ))?;
    let rows = statement.query_map(parameters, |row| {
        Ok(AttachmentRow {
            id: row.get(0)?,
            item_id: row.get(1)?,
            comment_id: row.get(2)?,
            path: row.get(3)?,
            name: row.get(4)?,
            mime_type: row.get(5)?,
            size: row.get(6)?,
            managed: row.get::<_, i64>(7)? != 0,
            jira_attachment_id: row.get(8)?,
            jira_sync_error: row.get(9)?,
            created_at: row.get(10)?,
        })
    })?;
    rows.collect()
}

/// `basename(name.replace(/\\/g, "/"))`, then printable characters only, trimmed, or
/// `attachment` (`safeDisplayName`).
pub fn safe_display_name(name: &str) -> String {
    let slashed = name.replace('\\', "/");
    let trimmed = slashed.trim_end_matches('/');
    let leaf = trimmed.rsplit('/').next().unwrap_or_default();
    let kept: String = leaf
        .chars()
        .filter(|character| {
            let code = u32::from(*character);
            code >= 32 && code != 127
        })
        .collect();
    let kept = crate::ported::js_trim(&kept);
    if kept.is_empty() {
        "attachment".to_owned()
    } else {
        kept.to_owned()
    }
}

/// `extname(name)`, POSIX: from the last dot of the last segment, unless that dot starts it.
fn extname(name: &str) -> &str {
    let leaf = name.trim_end_matches('/');
    let leaf = leaf.rsplit('/').next().unwrap_or_default();
    match leaf.rfind('.') {
        Some(0) | None => "",
        Some(at) => &leaf[at..],
    }
}

/// `finalPath(id, name)`'s extension: the first twenty units of `extname`, letters, digits and
/// dots only.
pub fn stored_extension(name: &str) -> String {
    client::js_slice(extname(name), 20)
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '.')
        .collect()
}

/// `mimeTypeFor(name, data)`: what the bytes say, else the extension, else octet-stream.
pub fn mime_type_for(name: &str, data: &[u8]) -> String {
    let starts = |prefix: &[u8]| data.len() >= prefix.len() && &data[..prefix.len()] == prefix;
    if starts(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "image/png".into();
    }
    if starts(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg".into();
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return "image/gif".into();
    }
    if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    if starts(b"%PDF-") {
        return "application/pdf".into();
    }
    match extname(name).to_lowercase().as_str() {
        ".txt" | ".log" => "text/plain",
        ".md" => "text/markdown",
        ".json" => "application/json",
        ".csv" => "text/csv",
        _ => "application/octet-stream",
    }
    .into()
}

/// What `storeImported` stored.
struct Stored {
    id: String,
    path: PathBuf,
    name: String,
    mime_type: String,
    size: u64,
    created_at: i64,
}

/// What a pull runs with.
pub struct Puller<'a> {
    pub store: &'a Store,
    pub writer: &'a Writer,
    pub http: &'a Http,
    pub credentials: &'a Credentials,
    /// `<userData>/attachments`, the backend's `AttachmentStorage` root.
    pub attachments: &'a Path,
    /// Where a relative stored path is read from: the backend's own cwd.
    pub cwd: &'a Path,
    /// What a write owes, told once it has committed.
    pub owe: &'a dyn Fn(Owed),
}

/// How one remote file went: on to the next, or the pull stops (the item stopped mirroring).
enum Next {
    Added,
    Continue,
    Stop,
}

impl Puller<'_> {
    fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        self.store.read(read)
    }

    /// `stillMirrors(db, item)`.
    fn still_mirrors(&self, item: &Item) -> Result<bool, String> {
        let current = self.read(|connection| jira_state(connection, &item.id))?;
        Ok(current.key.is_some() && current.key == item.jira.key && current.sync)
    }

    fn jira_for(&self, project_id: &str) -> Result<Result<Bound, String>, String> {
        self.store
            .read(|connection| Ok(drain::jira_for(connection, self.credentials, project_id)))?
    }

    /// The tick (`startJiraPull`'s `tick`): pending items first, then the sweep when it is due.
    /// What it pulled, or nothing when there was nothing to do.
    pub async fn tick(
        &self,
        last_pull_at: &std::cell::Cell<i64>,
    ) -> Result<Option<Pulled>, String> {
        let minutes = self.pull_minutes()?;
        let now = self.writer.now();
        #[allow(clippy::cast_precision_loss)]
        let sweep =
            minutes.filter(|minutes| (now - last_pull_at.get()) as f64 >= minutes * 60_000.0);
        let draining = self.read(has_pull_pending)?;
        if sweep.is_none() && !draining {
            return Ok(None);
        }
        if sweep.is_some() {
            last_pull_at.set(now);
        }
        let mut results = Vec::new();
        if draining {
            results.push(self.pull_pending().await?);
        }
        if let Some(minutes) = sweep {
            results.push(self.pull_everything(minutes).await?);
        }
        Ok(Some(if results.is_empty() {
            Pulled::default()
        } else {
            combine(results)
        }))
    }

    /// `jiraPullMinutes(db)`: `None` when the sweep is off; a number that is not one (NaN) is a
    /// sweep never due.
    fn pull_minutes(&self) -> Result<Option<f64>, String> {
        match self.store.setting(PULL_MINUTES_KEY)? {
            None => Ok(Some(DEFAULT_PULL_MINUTES)),
            Some(Value::Null) => {
                Err("TypeError: Cannot read properties of null (reading 'minutes')".into())
            }
            Some(Value::Object(setting)) => Ok(match setting.get("minutes") {
                Some(Value::Null) => None,
                None => Some(f64::NAN),
                Some(other) => Some(crate::ported::js::to_number(other)),
            }),
            Some(_) => Ok(Some(f64::NAN)),
        }
    }

    /// `pullPending(db, context, storage)`.
    async fn pull_pending(&self) -> Result<Pulled, String> {
        let mut results = Vec::new();
        for item in self.read(list_pull_pending)? {
            let askable = self.read(|connection| Ok(askable_project_id(connection, &item)))??;
            let Some(askable) = askable else {
                continue;
            };
            if !self.read(|connection| Ok(is_connected(connection, &askable)))?? {
                continue;
            }
            let result = self.pull_item(&item.id).await?;
            if result.problem.is_none()
                && let Some(mirroring) = &item.jira.key
            {
                self.clear_pull_pending(&item.id, mirroring)?;
            }
            results.push(result);
        }
        Ok(if results.is_empty() {
            Pulled::default()
        } else {
            combine(results)
        })
    }

    /// `clearJiraPullPending(db, itemId, mirroring)`: only while the item still mirrors that key.
    fn clear_pull_pending(&self, item_id: &str, mirroring: &str) -> Result<(), String> {
        let now = self.writer.now();
        self.writer.write(|transaction| {
            let held = jira_state(transaction, item_id)?;
            if held.key.as_deref() != Some(mirroring) {
                return Ok(());
            }
            write_jira_state(
                transaction,
                item_id,
                &JiraState {
                    pull_pending: false,
                    ..held
                },
                now,
            )
        })
    }

    /// `pullEverything`: every connected project, oldest binding first.
    async fn pull_everything(&self, since_minutes: f64) -> Result<Pulled, String> {
        let mut results = Vec::new();
        for (project, binding) in self.read(|connection| Ok(list_bindings(connection)))?? {
            if drain::is_bound(&binding) {
                results.push(self.pull_project(&project, since_minutes).await?);
            }
        }
        Ok(if results.is_empty() {
            Pulled::default()
        } else {
            combine(results)
        })
    }

    /// `pullProject`: one search for what moved, then each mirrored issue in it.
    async fn pull_project(&self, project_id: &str, since_minutes: f64) -> Result<Pulled, String> {
        let bound = match self.jira_for(project_id)? {
            Ok(bound) => bound,
            Err(reason) => return Ok(Pulled::problem(reason)),
        };
        let items = self.read(list_items)?;
        let mut mirrored: Vec<(String, Item)> = Vec::new();
        let mut candidates: Vec<&Item> = items
            .iter()
            .filter(|item| item.project_id.as_deref() == Some(project_id))
            .collect();
        for item in &items {
            if item.project_id.is_none()
                && item.jira.key.is_some()
                && self
                    .read(|connection| Ok(askable_project_id(connection, item)))??
                    .as_deref()
                    == Some(project_id)
            {
                candidates.push(item);
            }
        }
        for item in candidates {
            if let (Some(key), true) = (&item.jira.key, item.jira.sync) {
                // `new Map(entries)`: a later entry for the same key replaces the earlier one in place.
                match mirrored.iter_mut().find(|(held, _)| held == key) {
                    Some(entry) => entry.1 = item.clone(),
                    None => mirrored.push((key.clone(), item.clone())),
                }
            }
        }
        if mirrored.is_empty() {
            return Ok(Pulled::default());
        }
        let window = (since_minutes * 3.0).max(15.0);
        let jql = format!(
            "project = \"{}\" AND updated >= \"-{}m\"",
            bound
                .binding
                .get("projectKey")
                .map(client::js_string)
                .unwrap_or_default(),
            crate::ported::js::number(window)
        );
        let changed = match client::search(self.http, &bound.connection, &jql, 100).await {
            Ok(changed) => changed,
            Err(error) => return Ok(Pulled::problem(error.message)),
        };
        let mut results = Vec::new();
        for issue in changed {
            let key = client::js_string(&issue.key);
            if let Some((_, item)) = mirrored.iter().find(|(held, _)| *held == key) {
                let item = item.clone();
                results.push(self.pull_one(&bound, &item, Some(issue)).await);
            }
        }
        Ok(if results.is_empty() {
            Pulled::default()
        } else {
            combine(results)
        })
    }

    /// `pullItem`: one item, and its mirrored children, each asked of its own project's Jira.
    async fn pull_item(&self, item_id: &str) -> Result<Pulled, String> {
        let Some(item) = self.read(|connection| get_item(connection, item_id))? else {
            return Ok(Pulled::problem("That ticket no longer exists.".into()));
        };
        let Some(key) = item.jira.key.clone() else {
            return Ok(Pulled::problem(format!(
                "{} is not mirrored to a Jira issue.",
                item.key
            )));
        };
        if !item.jira.sync {
            return Ok(Pulled::problem(format!(
                "{} has Jira sync switched off, so nothing was pulled.",
                item.key
            )));
        }
        let mut connections: HashMap<String, Result<Bound, String>> = HashMap::new();
        let Some(askable) = self.read(|connection| Ok(askable_project_id(connection, &item)))??
        else {
            return Ok(Pulled::problem(format!(
                "{} is on no project connected to {} in Jira, so there is nothing to ask.",
                item.key,
                jira_project_of(&key)
            )));
        };
        let connection = self.jira_for(&askable)?;
        connections.insert(askable.clone(), connection.clone());
        let bound = match connection {
            Ok(bound) => bound,
            Err(reason) => return Ok(Pulled::problem(reason)),
        };
        let children: Vec<Item> = self
            .read(list_items)?
            .into_iter()
            .filter(|child| {
                child.parent_id.as_deref() == Some(item.id.as_str())
                    && child.jira.key.is_some()
                    && child.jira.sync
            })
            .collect();
        let mut results = vec![self.pull_one(&bound, &item, None).await];
        for child in children {
            let project = self.read(|connection| Ok(askable_project_id(connection, &child)))??;
            let Some(project) = project else {
                continue;
            };
            if !self.read(|connection| Ok(is_connected(connection, &project)))?? {
                continue;
            }
            let connection = match connections.get(&project) {
                Some(known) => known.clone(),
                None => {
                    let resolved = self.jira_for(&project)?;
                    connections.insert(project.clone(), resolved.clone());
                    resolved
                }
            };
            match connection {
                Err(reason) => results.push(Pulled::problem(format!(
                    "{} ({}): {reason}",
                    child.key,
                    child.jira.key.clone().unwrap_or_default()
                ))),
                Ok(bound) => results.push(self.pull_one(&bound, &child, None).await),
            }
        }
        Ok(combine(results))
    }

    /// `abandoned(item)`.
    fn abandoned(item: &Item) -> Pulled {
        Pulled::problem(format!(
            "{} stopped mirroring {} while that issue was being read, so nothing from it was applied.",
            item.key,
            item.jira.key.clone().unwrap_or_default()
        ))
    }

    /// `pullOne`: the issue (or the one the sweep already read), its comments, its fields and
    /// its files; anything that throws is the item's problem.
    async fn pull_one(&self, bound: &Bound, item: &Item, prefetched: Option<Issue>) -> Pulled {
        let key = item.jira.key.clone().unwrap_or_default();
        match self.pull_one_inner(bound, item, &key, prefetched).await {
            Ok(pulled) => pulled,
            Err(error) => Pulled::problem(format!("{} ({key}): {error}", item.key)),
        }
    }

    async fn pull_one_inner(
        &self,
        bound: &Bound,
        item: &Item,
        key: &str,
        prefetched: Option<Issue>,
    ) -> Result<Pulled, String> {
        let connection = &bound.connection;
        let issue = match prefetched {
            Some(issue) => issue,
            None => client::get_issue(self.http, connection, key)
                .await
                .map_err(|error| error.message)?,
        };
        if !self.still_mirrors(item)? {
            return Ok(Self::abandoned(item));
        }
        let comments = self.pull_comments(bound, item, key).await?;
        if !self.still_mirrors(item)? {
            return Ok(Self::abandoned(item));
        }
        let edits = self.reconcile_fields(item, &issue.summary, &issue.description)?;
        let files = self.sync_attachments(bound, item).await?;
        Ok(Pulled {
            comments,
            edits,
            attachments: files.added + files.removed,
            skipped: files.skipped,
            problem: (!files.problems.is_empty()).then(|| files.problems.join("\n")),
        })
    }

    /// `pullComments`: each Jira comment EO does not already hold, as a person's.
    async fn pull_comments(&self, bound: &Bound, item: &Item, key: &str) -> Result<usize, String> {
        let remote = client::comments(self.http, &bound.connection, key)
            .await
            .map_err(|error| error.message)?;
        if remote.is_empty() {
            return Ok(0);
        }
        if !self.still_mirrors(item)? {
            return Ok(0);
        }
        let ids: Vec<&str> = remote.iter().map(|comment| comment.id.as_str()).collect();
        let known: HashSet<String> = self.read(|connection| {
            let marks = vec!["?"; ids.len()].join(", ");
            let mut statement = connection.prepare(&format!(
                "SELECT jira_comment_id FROM jira_comment_links WHERE jira_comment_id IN ({marks})"
            ))?;
            let rows =
                statement.query_map(rusqlite::params_from_iter(ids.iter()), |row| row.get(0))?;
            rows.collect()
        })?;
        let mut added = 0;
        for comment in &remote {
            if comment.id.is_empty() || known.contains(&comment.id) {
                continue;
            }
            let body = format!("**{}** in Jira:\n\n{}", comment.author, comment.body);
            let now = self.writer.now();
            let id = self.writer.new_id();
            let (_, effects) = self.writer.write(|transaction| {
                crate::ported::items_writes::post_core_comment(
                    transaction,
                    now,
                    id,
                    &item.id,
                    &body,
                    Some(comment.id.clone()),
                )
            })?;
            (self.owe)(Owed {
                effects,
                changed: None,
            });
            added += 1;
        }
        Ok(added)
    }

    /// `reconcileFields`: Jira's summary, description and criteria win, and what they replaced
    /// is said in a note.
    fn reconcile_fields(
        &self,
        item: &Item,
        summary: &str,
        description: &str,
    ) -> Result<usize, String> {
        let mut title = None;
        let mut body = None;
        let mut spec = None;
        let mut changes: Vec<String> = Vec::new();
        if !summary.is_empty() && summary != item.title {
            title = Some(summary.to_owned());
            changes.push(format!("**Title** was:\n\n> {}", item.title));
        }
        if let Some(held) = &item.body {
            let written = desktop_packs_developer_jira_rs::port::to_jira_description(
                json!({ "body": held, "spec": item.spec }),
            )?;
            if !description.is_empty() && description != written {
                let remote = desktop_packs_developer_jira_rs::port::split_jira_description(
                    description.to_owned(),
                )?;
                let remote_body = remote
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !remote_body.is_empty() && remote_body != held {
                    body = Some(remote_body.to_owned());
                    changes.push(format!(
                        "**Description** was:\n\n> {}",
                        held.replace('\n', "\n> ")
                    ));
                }
                let mine = acceptance_criteria_of(&item.spec);
                let criteria: Vec<String> = remote
                    .get("criteria")
                    .and_then(Value::as_array)
                    .map(|lines| {
                        lines
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if !criteria.is_empty() && criteria.join("\n") != mine.join("\n") {
                    let mut next = item.spec.as_object().cloned().unwrap_or_default();
                    next.insert("acceptance_criteria".into(), json!(criteria));
                    spec = Some(Value::Object(next));
                    changes.push(if mine.is_empty() {
                        "**Acceptance criteria** came from Jira — EO had none recorded.".to_owned()
                    } else {
                        let lines: Vec<String> =
                            mine.iter().map(|line| format!("> - {line}")).collect();
                        format!("**Acceptance criteria** were:\n\n{}", lines.join("\n"))
                    });
                }
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let now = self.writer.now();
        let note = format!(
            "Updated from Jira — {} has changed.\n\n{}",
            item.jira.key.clone().unwrap_or_default(),
            changes.join("\n\n")
        );
        let id = self.writer.new_id();
        let (_, effects) = self.writer.write(|transaction| {
            transaction.execute(
                "UPDATE items SET updated_at = ?1, title = coalesce(?2, title), body = coalesce(?3, body), spec = coalesce(?4, spec) WHERE id = ?5",
                rusqlite::params![now, title, body, spec.map(|spec| spec.to_string()), item.id],
            )?;
            crate::ported::items_writes::post_core_comment(transaction, now, id, &item.id, &note, None)
        })?;
        (self.owe)(Owed {
            effects,
            changed: None,
        });
        Ok(changes.len())
    }

    /// `syncJiraAttachments`: files Jira no longer has taken off, files it has that EO does not
    /// brought on.
    async fn sync_attachments(&self, bound: &Bound, item: &Item) -> Result<FilesPulled, String> {
        let mut result = FilesPulled::default();
        let Some(key) = item.jira.key.clone().filter(|key| !key.is_empty()) else {
            return Ok(result);
        };
        let replica = self
            .writer
            .ask("isReplica", json!({ "itemId": item.id }))
            .await?;
        if replica == Value::Bool(true) {
            return Ok(result);
        }
        let before = self.read(|connection| {
            attachment_rows(
                connection,
                "attachments.item_id = ?1 ORDER BY attachments.created_at, attachments.id",
                &[&item.id],
            )
        })?;
        let remote = client::list_attachments(self.http, &bound.connection, &key)
            .await
            .map_err(|error| error.message)?;
        if !self.still_mirrors(item)? {
            return Ok(result);
        }
        let remote_ids: HashSet<&str> = remote.iter().map(|file| file.id.as_str()).collect();
        let deleting: HashSet<String> = self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT kind, payload FROM outbox WHERE (item_id = ?1 AND channel = 'jira') ORDER BY id ASC",
            )?;
            let rows = statement.query_map([&item.id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut ids = HashSet::new();
            for row in rows {
                let (kind, payload) = row?;
                if kind != "attachment_delete" {
                    continue;
                }
                if let Some(Value::String(id)) = serde_json::from_str::<Value>(&payload)
                    .ok()
                    .and_then(|payload| payload.get("jiraAttachmentId").cloned())
                {
                    ids.insert(id);
                }
            }
            Ok(ids)
        })?;

        for local in &before {
            let Some(remote_id) = &local.jira_attachment_id else {
                continue;
            };
            if remote_ids.contains(remote_id.as_str()) {
                continue;
            }
            if !self.still_mirrors(item)? {
                return Ok(result);
            }
            let removed = if local.comment_id.is_none() {
                self.remove_item_attachment(&local.id)?
            } else {
                self.delete_locally(&local.id)?
            };
            if let Some(removed) = removed {
                if removed.managed {
                    match std::fs::remove_file(self.cwd.join(&removed.path)) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.to_string()),
                    }
                }
                result.removed += 1;
            }
        }

        for file in &remote {
            #[allow(clippy::cast_precision_loss)]
            if file.size > MAX_ATTACHMENT_BYTES as f64 {
                result.skipped += 1;
                continue;
            }
            if deleting.contains(&file.id) || self.find_by_jira_id(&item.id, &file.id)? {
                continue;
            }
            match self.bring_in(bound, item, file).await {
                Ok(Next::Added) => result.added += 1,
                Ok(Next::Continue) => {}
                Ok(Next::Stop) => return Ok(result),
                Err(message) => result
                    .problems
                    .push(format!("{}: {message}", file.filename)),
            }
        }
        Ok(result)
    }

    /// One remote file: downloaded, stored, and put on the item.
    async fn bring_in(
        &self,
        bound: &Bound,
        item: &Item,
        file: &client::Attachment,
    ) -> Result<Next, String> {
        let data =
            client::download_attachment(self.http, &bound.connection, file, MAX_ATTACHMENT_BYTES)
                .await?;
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "{} is larger than the 20 MB attachment limit.",
                file.filename
            ));
        }
        if !self.still_mirrors(item)? {
            return Ok(Next::Stop);
        }
        let stored = self.store_imported(&file.filename, &file.mime_type, &data)?;
        if !self.still_mirrors(item)? {
            let _ = std::fs::remove_file(&stored.path);
            return Ok(Next::Stop);
        }
        let added = self.writer.write(|transaction| {
            transaction.execute(
                "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
                 VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, 1, NULL, ?7)",
                rusqlite::params![
                    stored.id,
                    item.id,
                    stored.path.to_string_lossy(),
                    stored.name,
                    stored.mime_type,
                    i64::try_from(stored.size).unwrap_or(i64::MAX),
                    stored.created_at
                ],
            )?;
            transaction.execute(
                "INSERT INTO jira_attachment_links (attachment_id, jira_attachment_id) VALUES (?1, ?2)",
                rusqlite::params![stored.id, file.id],
            )
        });
        if let Err(error) = added {
            let _ = std::fs::remove_file(&stored.path);
            if !self.find_by_jira_id(&item.id, &file.id)? {
                return Err(error);
            }
            return Ok(Next::Continue);
        }
        (self.owe)(Owed {
            effects: vec![json!({
                "kind": "itemAttachmentsChanged",
                "itemId": item.id,
                "added": [stored.id],
                "removed": [],
            })],
            changed: None,
        });
        Ok(Next::Added)
    }

    /// `findAttachmentByJiraId(db, itemId, jiraAttachmentId)`.
    fn find_by_jira_id(&self, item_id: &str, jira_id: &str) -> Result<bool, String> {
        self.read(|connection| {
            Ok(!attachment_rows(
                connection,
                "(attachments.item_id = ?1 AND jira_attachment_links.jira_attachment_id = ?2)",
                &[&item_id, &jira_id],
            )?
            .is_empty())
        })
    }

    /// `removeItemAttachment(db, id, { tellJira: false })`: the item's own file, its removal noted
    /// and announced.
    fn remove_item_attachment(&self, id: &str) -> Result<Option<AttachmentRow>, String> {
        let now = self.writer.now();
        let removed = self.writer.write(|transaction| {
            let Some(row) = attachment_rows(transaction, "attachments.id = ?1", &[&id])?.into_iter().next() else {
                return Ok(None);
            };
            if row.comment_id.is_some() {
                return Ok(None);
            }
            transaction.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
            transaction.execute(
                "INSERT INTO attachment_removals (attachment_id, item_id, removed_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                rusqlite::params![id, row.item_id, now],
            )?;
            Ok(Some(row))
        })?;
        if let Some(row) = &removed {
            (self.owe)(Owed {
                effects: vec![json!({
                    "kind": "itemAttachmentsChanged",
                    "itemId": row.item_id,
                    "added": [],
                    "removed": [row.removed()],
                })],
                changed: None,
            });
        }
        Ok(removed)
    }

    /// `deleteAttachmentLocally(db, id)`: a comment's file, gone with nothing announced.
    fn delete_locally(&self, id: &str) -> Result<Option<AttachmentRow>, String> {
        self.writer.write(|transaction| {
            let Some(row) = attachment_rows(transaction, "attachments.id = ?1", &[&id])?
                .into_iter()
                .next()
            else {
                return Ok(None);
            };
            transaction.execute("DELETE FROM attachments WHERE id = ?1", [id])?;
            Ok(Some(row))
        })
    }

    /// `AttachmentStorage.storeImported`: `<root>/files/<id><ext>`, written to a `.part` beside it
    /// and renamed into place.
    fn store_imported(&self, name: &str, mime_type: &str, data: &[u8]) -> Result<Stored, String> {
        let name_shown = safe_display_name(name);
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "{name_shown} is larger than the 20 MB attachment limit."
            ));
        }
        let id = self.writer.new_id();
        let trimmed = crate::ported::js_trim(mime_type);
        let mime_type = if trimmed.is_empty() {
            mime_type_for(&name_shown, data)
        } else {
            trimmed.to_owned()
        };
        let files = self.attachments.join("files");
        let path = files.join(format!("{id}{}", stored_extension(&name_shown)));
        let partial = PathBuf::from(format!("{}.part", path.to_string_lossy()));
        std::fs::create_dir_all(&files).map_err(|error| error.to_string())?;
        let written = (|| -> Result<u64, String> {
            use std::io::Write;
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
                return Err(format!("{name_shown} failed attachment validation."));
            }
            std::fs::rename(&partial, &path).map_err(|error| error.to_string())?;
            Ok(size)
        })();
        match written {
            Ok(size) => Ok(Stored {
                id,
                path,
                name: name_shown,
                mime_type,
                size,
                created_at: self.writer.now(),
            }),
            Err(error) => {
                let _ = std::fs::remove_file(&partial);
                let _ = std::fs::remove_file(&path);
                Err(error)
            }
        }
    }
}

/// `AttachmentPullResult`.
#[derive(Debug, Default)]
struct FilesPulled {
    added: usize,
    removed: usize,
    skipped: usize,
    problems: Vec<String>,
}

/// `setJiraState`: the row written, or removed when it says nothing a default would not.
fn write_jira_state(
    connection: &rusqlite::Connection,
    item_id: &str,
    state: &JiraState,
    now: i64,
) -> rusqlite::Result<()> {
    if state.key.is_none() && state.id.is_none() && state.sync && !state.pull_pending {
        connection.execute(
            "DELETE FROM item_extensions WHERE (item_id = ?1 AND extension = 'jira')",
            [item_id],
        )?;
        return Ok(());
    }
    let data = json!({ "key": state.key, "id": state.id, "sync": state.sync, "pullPending": state.pull_pending });
    connection.execute(
        "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, 'jira', ?2, ?3) \
         ON CONFLICT (item_id, extension) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        rusqlite::params![item_id, data.to_string(), now],
    )?;
    Ok(())
}
