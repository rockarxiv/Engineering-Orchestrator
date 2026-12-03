//! The outbox drain (`outbox/drain.ts`, `drainLoop.ts`) and its one channel's sender, Jira's
//! (`packs/developer/jira/sender.ts`, `connection.ts`), in the core.
//!
//! Every twenty seconds (`EO_OUTBOX_INTERVAL_MS`, as the backend reads it), one drain at a time
//! and no tick at launch: each due push of the `jira` channel, oldest first, is sent; an item
//! whose push failed holds its later ones back until the next drain. A push that lands is
//! deleted; one retrying cannot help is dropped, with a note on the item where silence would hide
//! it (invariant 8); one that failed is retried after 30 s, 1, 2, 4, 8 and 16 minutes, and after
//! six attempts given up on with a note — except a file's upload or deletion, which keeps
//! retrying, since dropping it would leave the two systems disagreeing for good.
//!
//! The rule for every mixed step (rust/CORE.md §2): the backend writes the same rows (it queues
//! pushes inside its own writes, and `jira:outbox`, a disconnect's discard and `jira:*`'s binding
//! saves are each in one `db.transaction`), so each write here — a push's deletion with its link
//! or its note, a retry's count, a binding's transition fields — is one `BEGIN IMMEDIATE`
//! transaction that reads what it changes. Between them is the network, as between the
//! TypeScript's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::client::{self, Connection, Flavour, Http, JiraError};
use crate::ported::js;
use crate::ported::secrets::OsCrypt;
use crate::ported::store::Store;
use crate::ported::write::Writer;

/// `MAX_ATTEMPTS`.
pub const MAX_ATTEMPTS: i64 = 6;

/// `MAX_JIRA_COMMENT_CHARS`.
const MAX_JIRA_COMMENT_CHARS: usize = 30_000;

/// `JIRA_ALWAYS_SENT_FIELDS`.
const ALWAYS_SENT: [&str; 6] = [
    "project",
    "issuetype",
    "summary",
    "description",
    "parent",
    "reporter",
];

/// `backoffMs(attempts)`: 30 s, doubling, at most 16 minutes.
pub fn backoff_ms(attempts: i64) -> i64 {
    let doubled = 2_f64.powf(attempts as f64) * 30_000.0;
    #[allow(clippy::cast_possible_truncation)]
    let ms = doubled.min(16.0 * 60_000.0) as i64;
    ms
}

/// One queued push (`OutboxEntry`).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub item_id: String,
    pub workspace_id: String,
    pub kind: String,
    pub payload: Map<String, Value>,
    pub attempts: i64,
}

/// `SendOutcome`, as the Jira sender answers it: never an escalation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// Retrying cannot help: dropped, said on the item when `notify` says what.
    Dropped {
        error: String,
        notify: Option<String>,
    },
    Failed {
        error: String,
    },
}

/// What one drain did (`DrainResult`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drained {
    pub sent: usize,
    pub deferred: usize,
    pub dropped: usize,
    pub gave_up: usize,
}

/// What a write of the drain owes once it commits: effects (`commentPosted`, `mentionSettled`)
/// for the bus, and the item whose files changed (`settled`'s `items:changed`).
#[derive(Debug, Default)]
pub struct Owed {
    pub effects: Vec<Value>,
    pub changed: Option<String>,
}

/// `duePushes(db, channel, now, limit)`.
pub fn due_pushes(
    connection: &rusqlite::Connection,
    channel: &str,
    now: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Entry>> {
    let mut statement = connection.prepare(
        "SELECT id, item_id, workspace_id, kind, payload, attempts FROM outbox \
         WHERE (channel = ?1 AND next_attempt_at <= ?2) ORDER BY id ASC LIMIT ?3",
    )?;
    let rows = statement.query_map(rusqlite::params![channel, now, limit], |row| {
        let payload: String = row.get(4)?;
        Ok(Entry {
            id: row.get(0)?,
            item_id: row.get(1)?,
            workspace_id: row.get(2)?,
            kind: row.get(3)?,
            // `(row.payload ?? {})`: drizzle parses the column; what is not an object reads as one
            // with nothing in it, as `payload["…"]` reads it.
            payload: serde_json::from_str::<Value>(&payload)
                .ok()
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default(),
            attempts: row.get(5)?,
        })
    })?;
    rows.collect()
}

/// An item's `jira` extension as `readJiraState` reads it: its key and whether it syncs, or
/// `None` when there is no such item (`getItem`).
pub fn item_jira(
    connection: &rusqlite::Connection,
    item_id: &str,
) -> rusqlite::Result<Option<(Option<String>, bool)>> {
    let exists = connection
        .query_row("SELECT 1 FROM items WHERE id = ?1", [item_id], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Ok(None);
    }
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM item_extensions WHERE (item_id = ?1 AND extension = 'jira')",
            [item_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(Some(read_jira_state(data.as_deref())))
}

/// `readJiraState`: `JiraItemStateSchema.safeParse`, or the defaults (no key, syncing).
pub fn read_jira_state(data: Option<&str>) -> (Option<String>, bool) {
    let none = (None, true);
    let Some(Value::Object(fields)) = data.and_then(|data| serde_json::from_str(data).ok()) else {
        return none;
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
        (Some(key), Some(_), Some(sync), Some(_)) => (key, sync),
        _ => none,
    }
}

/// What `jiraFor` answers: a client's connection, the project and its parsed binding.
#[derive(Debug, Clone)]
pub struct Bound {
    pub connection: Connection,
    pub project_id: String,
    pub binding: Map<String, Value>,
}

/// Where the tokens are and what decrypts them (`CredentialsOptions`).
pub struct Credentials {
    pub directory: PathBuf,
    pub crypt: OsCrypt,
}

impl Credentials {
    /// `readToken(options, ownerId)`: the token, or `None` when there is none or it does not
    /// decrypt. An owner id that could not be a file name is refused, as `fileFor` throws.
    pub fn read(&self, owner_id: &str) -> Result<Option<String>, String> {
        if owner_id.is_empty()
            || !owner_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(format!(
                "Error: refusing to build a credential path from {}",
                Value::String(owner_id.to_owned())
            ));
        }
        let Ok(encrypted) = std::fs::read(self.directory.join(format!("jira-{owner_id}.bin")))
        else {
            return Ok(None);
        };
        Ok(self.crypt.decrypt_string(&encrypted).ok())
    }
}

/// `jiraFor(db, context, projectId)`: the connection, or the sentence that says why not.
pub fn jira_for(
    connection: &rusqlite::Connection,
    credentials: &Credentials,
    project_id: &str,
) -> Result<Result<Bound, String>, String> {
    let read = || -> rusqlite::Result<_> {
        let project: Option<String> = connection
            .query_row(
                "SELECT name FROM projects WHERE id = ?1",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        let binding: Option<Sql> = connection
            .query_row(
                "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok((project, binding))
    };
    let (project, binding) = read().map_err(|error| error.to_string())?;
    let Some(project_name) = project else {
        return Ok(Err("That project no longer exists.".into()));
    };
    let binding = match binding {
        None => None,
        Some(config) => Some(parse_binding(&config)?),
    };
    let connected = binding.as_ref().is_some_and(is_bound);
    let Some(binding) = binding.filter(|_| connected) else {
        return Ok(Err("This project is not connected to Jira.".into()));
    };
    let connection_id = binding
        .get("connectionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let site = connection
        .query_row(
            "SELECT id, name, base_url, flavour, email FROM jira_connections WHERE id = ?1",
            [&connection_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((site_id, site_name, base_url, flavour, email)) = site else {
        return Ok(Err(format!(
            "{project_name} points at a Jira connection that no longer exists — pick one in Settings."
        )));
    };
    let Some(token) = credentials.read(&site_id)? else {
        return Ok(Err(format!(
            "{site_name} has no stored token on this machine — reconnect it in Settings. Every project using it is affected."
        )));
    };
    Ok(Ok(Bound {
        connection: Connection {
            base_url,
            flavour: if flavour == "cloud" {
                Flavour::Cloud
            } else {
                Flavour::DataCenter
            },
            email,
            token,
        },
        project_id: project_id.to_owned(),
        binding,
    }))
}

/// `jiraForWorkspace`: the same, one hop from a workspace to its project.
pub fn jira_for_workspace(
    connection: &rusqlite::Connection,
    credentials: &Credentials,
    workspace_id: &str,
) -> Result<Result<Bound, String>, String> {
    let project: Option<String> = connection
        .query_row(
            "SELECT projects.id FROM workspaces INNER JOIN projects ON projects.id = workspaces.project_id WHERE workspaces.id = ?1",
            [workspace_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    match project {
        None => Ok(Err(
            "That repository is not on a project, so it mirrors nowhere.".into(),
        )),
        Some(project_id) => jira_for(connection, credentials, &project_id),
    }
}

/// `JiraBindingConfigSchema.parse` of the stored config: zod's error where it refuses it.
pub fn parse_binding(config: &Sql) -> Result<Map<String, Value>, String> {
    let raw = match config {
        Sql::Text(text) => {
            serde_json::from_str::<Value>(text).map_err(|error| error.to_string())?
        }
        _ => return Err("connector_bindings.config is not text".into()),
    };
    crate::ported::workspaces::parse_jira_binding(&raw).ok_or_else(|| {
        "ZodError: connector_bindings.config is refused by JiraBindingConfigSchema".into()
    })
}

/// `isJiraBound`: a site and a project on it.
pub fn is_bound(binding: &Map<String, Value>) -> bool {
    let set = |key: &str| binding.get(key).is_some_and(js::truthy);
    set("connectionId") && set("projectKey")
}

/// `withinJiraLimit(body)`.
pub fn within_jira_limit(body: &str) -> String {
    let length = client::js_length(body);
    if length <= MAX_JIRA_COMMENT_CHARS {
        return body.to_owned();
    }
    format!(
        "{}\n\n[{} more characters. Jira will not take a comment this long — the whole of it is on this ticket in EO.]",
        client::js_slice(body, MAX_JIRA_COMMENT_CHARS),
        length - MAX_JIRA_COMMENT_CHARS
    )
}

/// `describe(entry)`.
pub fn describe(kind: &str) -> &'static str {
    match kind {
        "status" => "a status change to Jira",
        "comment" => "a comment to Jira",
        "attachment_upload" => "an attachment to Jira",
        "attachment_delete" => "an attachment deletion to Jira",
        _ => "a branch name to Jira",
    }
}

/// `gaveUpNote()`.
pub const GAVE_UP_NOTE: &str = "Jira is now behind EO for this ticket. Nothing else is affected.";

/// `String(value ?? "")`.
fn text_or_empty(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(other) => client::js_string(other),
    }
}

/// The Jira channel's sender: what `createJiraSender` holds.
pub struct Sender<'a> {
    pub store: &'a Store,
    pub writer: &'a Writer,
    pub http: &'a Http,
    pub credentials: &'a Credentials,
    /// Where an attachment's relative `storage_path` is read from: the backend's own cwd.
    pub cwd: &'a Path,
}

impl Sender<'_> {
    /// `sendOne`: what happened, or the error the TypeScript would have thrown out of the drain.
    pub async fn send(&self, entry: &Entry) -> Result<Outcome, String> {
        let state = self
            .store
            .read(|connection| item_jira(connection, &entry.item_id))?;
        let Some((Some(key), sync)) =
            state.filter(|(key, _)| key.as_deref().is_some_and(|key| !key.is_empty()))
        else {
            return Ok(dropped("this ticket is no longer mirrored to Jira"));
        };
        if !sync {
            return Ok(dropped("this ticket has Jira sync switched off"));
        }
        let bound = match self.store.read(|connection| {
            Ok(jira_for_workspace(
                connection,
                self.credentials,
                &entry.workspace_id,
            ))
        })?? {
            Ok(bound) => bound,
            Err(reason) => {
                return Ok(Outcome::Dropped {
                    error: reason,
                    notify: None,
                });
            }
        };
        match self.send_kind(entry, &key, &bound).await {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                if entry.kind == "attachment_upload"
                    && let Some(Value::String(local)) = entry.payload.get("attachmentId")
                {
                    self.writer.write(|transaction| {
                        transaction.execute(
                            "UPDATE attachments SET jira_sync_error = ?1 WHERE id = ?2",
                            rusqlite::params![error, local],
                        )
                    })?;
                }
                Ok(Outcome::Failed { error })
            }
        }
    }

    async fn send_kind(&self, entry: &Entry, key: &str, bound: &Bound) -> Result<Outcome, String> {
        let connection = &bound.connection;
        let jira = |error: JiraError| error.message;
        match entry.kind.as_str() {
            "attachment_upload" => {
                let Some(Value::String(local)) = entry.payload.get("attachmentId") else {
                    return Ok(dropped("attachment upload has no local id"));
                };
                let attachment = self.store.read(|db| {
                    db.query_row(
                        "SELECT attachments.name, attachments.mime_type, attachments.storage_path, jira_attachment_links.jira_attachment_id \
                         FROM attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id \
                         WHERE attachments.id = ?1",
                        [local],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, Option<String>>(3)?,
                            ))
                        },
                    )
                    .optional()
                })?;
                // Deleted while queued, or already sent: nothing left to send.
                let Some((name, mime_type, path, None)) = attachment else {
                    return Ok(Outcome::Sent);
                };
                let data = std::fs::read(self.cwd.join(&path))
                    .map_err(|error| node_read_error(&error, &path))?;
                let created = client::upload_attachment(
                    self.http,
                    connection,
                    key,
                    &name,
                    &mime_type,
                    &data,
                    client::form_boundary(),
                )
                .await?;
                self.writer.write(|transaction| {
                    transaction.execute(
                        "INSERT INTO jira_attachment_links (attachment_id, jira_attachment_id) VALUES (?1, ?2) \
                         ON CONFLICT (attachment_id) DO UPDATE SET jira_attachment_id = excluded.jira_attachment_id",
                        rusqlite::params![local, created.id],
                    )?;
                    transaction.execute(
                        "UPDATE attachments SET jira_sync_error = NULL WHERE id = ?1",
                        [local],
                    )
                })?;
                Ok(Outcome::Sent)
            }
            "attachment_delete" => {
                let Some(Value::String(remote)) = entry.payload.get("jiraAttachmentId") else {
                    return Ok(dropped("attachment deletion has no Jira id"));
                };
                match client::delete_attachment(self.http, connection, remote).await {
                    // Jira not having it is the state wanted.
                    Ok(()) => Ok(Outcome::Sent),
                    Err(error) if error.status == 404 => Ok(Outcome::Sent),
                    Err(error) => Err(error.message),
                }
            }
            "comment" => {
                let author = match entry.payload.get("authorType").and_then(Value::as_str) {
                    Some("agent") => "an EO agent",
                    Some("module") => "an EO module",
                    _ => "EO",
                };
                let body = within_jira_limit(&text_or_empty(entry.payload.get("body")));
                let created = client::add_comment(
                    self.http,
                    connection,
                    key,
                    &format!("{body}\n\n— via {author}"),
                )
                .await
                .map_err(jira)?;
                if !created.is_empty()
                    && let Some(Value::String(local)) = entry.payload.get("commentId")
                {
                    self.writer.write(|transaction| {
                        transaction.execute(
                            "INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (?1, ?2) \
                             ON CONFLICT (comment_id) DO UPDATE SET jira_comment_id = excluded.jira_comment_id",
                            rusqlite::params![local, created],
                        )
                    })?;
                }
                Ok(Outcome::Sent)
            }
            "branch" => {
                let branch = text_or_empty(entry.payload.get("branch"));
                client::add_comment(self.http, connection, key, &format!("Branch: {branch}"))
                    .await
                    .map_err(jira)?;
                Ok(Outcome::Sent)
            }
            _ => {
                let to_step = match entry.payload.get("toStepId") {
                    None => "undefined".to_owned(),
                    Some(value) => client::js_string(value),
                };
                self.push_status(bound, key, &to_step).await
            }
        }
    }

    /// `pushStatus`: the issue moved to whatever this step maps to, by name.
    async fn push_status(
        &self,
        bound: &Bound,
        key: &str,
        to_step: &str,
    ) -> Result<Outcome, String> {
        let connection = &bound.connection;
        let target = match bound
            .binding
            .get("statusMap")
            .and_then(|map| map.get(to_step))
        {
            Some(Value::String(target)) if !target.is_empty() => target.clone(),
            _ => {
                return Ok(dropped(&format!("no Jira status mapped for \"{to_step}\"")));
            }
        };
        let wanted_lower = target.to_lowercase();
        let available = client::transitions(self.http, connection, key)
            .await
            .map_err(|error| error.message)?;
        if let Some(found) = available
            .iter()
            .find(|transition| transition.to_status.to_lowercase() == wanted_lower)
        {
            let wanted: Vec<&Value> = found
                .fields
                .iter()
                .filter(|field| {
                    field.get("required").is_some_and(js::truthy)
                        && !ALWAYS_SENT
                            .contains(&field.get("id").and_then(Value::as_str).unwrap_or_default())
                })
                .collect();
            let empty = Map::new();
            let stored = bound
                .binding
                .get("transitionFields")
                .and_then(|fields| fields.get(&target))
                .and_then(|config| config.get("values"))
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let id_of = |field: &Value| {
                field
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let name_of = |field: &Value| match field.get("name") {
                Some(name) => client::js_string(name),
                None => "undefined".to_owned(),
            };
            let missing: Vec<&&Value> = wanted
                .iter()
                .filter(|field| !stored.contains_key(&id_of(field)))
                .collect();
            if !wanted.is_empty() {
                self.remember_requirement(bound, &target, &wanted)?;
            }
            if !missing.is_empty() {
                let names: Vec<String> = missing.iter().map(|field| name_of(field)).collect();
                let bold: Vec<String> = names.iter().map(|name| format!("**{name}**")).collect();
                let them = if missing.len() == 1 { "it" } else { "them" };
                return Ok(Outcome::Dropped {
                    error: format!("missing {}", names.join(", ")),
                    notify: Some(format!(
                        "Jira will not move {key} to \"{target}\" without {}. Retrying cannot help.\n\nSettings → Jira → Transition fields now has {them}; fill {them} in and later moves will go through.",
                        bold.join(" and ")
                    )),
                });
            }
            let send = (!wanted.is_empty()).then(|| {
                Value::Object(
                    wanted
                        .iter()
                        .map(|field| {
                            let id = id_of(field);
                            let value = stored.get(&id).cloned().unwrap_or(Value::Null);
                            (id, value)
                        })
                        .collect(),
                )
            });
            client::transition(self.http, connection, key, &found.id, send)
                .await
                .map_err(|error| error.message)?;
            return Ok(Outcome::Sent);
        }
        let issue = client::get_issue(self.http, connection, key)
            .await
            .map_err(|error| error.message)?;
        if issue.status.to_lowercase() == wanted_lower {
            return Ok(Outcome::Sent);
        }
        let offered: Vec<&str> = available
            .iter()
            .map(|transition| transition.to_status.as_str())
            .collect();
        let offered = offered.join(", ");
        Ok(Outcome::Dropped {
            error: format!("no transition to \"{target}\""),
            notify: Some(format!(
                "Jira would not move {key} from \"{}\" to \"{target}\". It offered: {}.\n\nThe EO ticket moved anyway; Jira is behind for this one.",
                issue.status,
                if offered.is_empty() {
                    "nothing"
                } else {
                    &offered
                }
            )),
        })
    }

    /// `rememberRequirement`: what this transition asks for, written onto the binding unless it
    /// already says so; the values a person filled in kept.
    fn remember_requirement(
        &self,
        bound: &Bound,
        status: &str,
        wanted: &[&Value],
    ) -> Result<(), String> {
        let empty = Map::new();
        let existing = bound
            .binding
            .get("transitionFields")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let requires: Vec<Value> = wanted
            .iter()
            .map(|field| {
                let get = |name: &str| field.get(name).cloned().unwrap_or(Value::Null);
                json!({
                    "id": get("id"),
                    "name": get("name"),
                    "schemaType": get("schemaType"),
                    "allowedValues": get("allowedValues"),
                })
            })
            .collect();
        let held = existing
            .get(status)
            .and_then(|config| config.get("requires"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        // `JSON.stringify(a) === JSON.stringify(b)`: the text, key order included, which `Value`'s
        // own equality does not weigh.
        let (held, wanted) = (
            serde_json::to_string(&held).unwrap_or_default(),
            serde_json::to_string(&requires).unwrap_or_default(),
        );
        let same = held == wanted;
        if same {
            return Ok(());
        }
        let mut fields = existing.clone();
        let values = existing
            .get(status)
            .and_then(|config| config.get("values"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        fields.insert(
            status.to_owned(),
            json!({ "requires": requires, "values": values }),
        );
        let mut patch = Map::new();
        patch.insert("transitionFields".into(), Value::Object(fields));
        save_binding(self.writer, &bound.project_id, patch)
    }
}

/// `saveJiraBinding(db, projectId, patch)`: the patch laid over what is stored now, parsed, and
/// written, or a binding made where the project has none.
pub fn save_binding(
    writer: &Writer,
    project_id: &str,
    patch: Map<String, Value>,
) -> Result<(), String> {
    let now = writer.now();
    let fresh = writer.new_id();
    writer.write(|transaction| {
        let current: Option<(String, Sql)> = transaction
            .query_row(
                "SELECT id, config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
                [project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let mut merged = match &current {
            Some((_, config)) => parse_binding(config).map_err(crate::core::jobs::rows::broken)?,
            None => Map::new(),
        };
        merged.extend(patch);
        let config = crate::ported::workspaces::parse_jira_binding(&Value::Object(merged))
            .ok_or_else(|| crate::core::jobs::rows::broken("ZodError: the binding is refused by JiraBindingConfigSchema"))?;
        let text = Value::Object(config).to_string();
        match current {
            Some((id, _)) => transaction.execute(
                "UPDATE connector_bindings SET config = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![text, now, id],
            )?,
            None => transaction.execute(
                "INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES (?1, ?2, 'jira', ?3, ?4, ?4)",
                rusqlite::params![fresh, project_id, text, now],
            )?,
        };
        Ok(())
    })
}

fn dropped(error: &str) -> Outcome {
    Outcome::Dropped {
        error: error.to_owned(),
        notify: None,
    }
}

/// What Node's `readFile` rejects with, in its words where they are fixed.
fn node_read_error(error: &std::io::Error, path: &str) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => format!("ENOENT: no such file or directory, open '{path}'"),
        std::io::ErrorKind::PermissionDenied => format!("EACCES: permission denied, open '{path}'"),
        std::io::ErrorKind::IsADirectory => {
            "EISDIR: illegal operation on a directory, read".to_owned()
        }
        _ => error.to_string(),
    }
}

/// One drain of the `jira` channel (`drainChannel`): every due push in order, each one's write in
/// its own transaction, and what the writes owe told through `owe` as each commits.
pub async fn drain_channel(
    sender: &Sender<'_>,
    now: i64,
    owe: &dyn Fn(Owed),
) -> Result<Drained, String> {
    let mut result = Drained::default();
    let mut blocked: HashSet<String> = HashSet::new();
    let due = sender
        .store
        .read(|connection| due_pushes(connection, "jira", now, 50))?;
    for entry in due {
        if blocked.contains(&entry.item_id) {
            continue;
        }
        let outcome = sender.send(&entry).await?;
        let files = entry.kind == "attachment_upload" || entry.kind == "attachment_delete";
        let changed = files.then(|| entry.item_id.clone());
        let writer = sender.writer;
        match outcome {
            Outcome::Sent => {
                complete(writer, &entry.id)?;
                result.sent += 1;
                owe(Owed {
                    effects: Vec::new(),
                    changed,
                });
            }
            Outcome::Dropped { notify, .. } => {
                let effects = complete_with_note(writer, &entry, notify.as_deref())?;
                result.dropped += 1;
                owe(Owed { effects, changed });
            }
            Outcome::Failed { error } => {
                blocked.insert(entry.item_id.clone());
                if !files && entry.attempts + 1 >= MAX_ATTEMPTS {
                    let note = format!(
                        "Gave up sending {} after {MAX_ATTEMPTS} attempts: {error}\n\n{GAVE_UP_NOTE}",
                        describe(&entry.kind)
                    );
                    let effects = complete_with_note(writer, &entry, Some(&note))?;
                    result.gave_up += 1;
                    owe(Owed { effects, changed });
                    continue;
                }
                defer(writer, &entry.id, now + backoff_ms(entry.attempts), &error)?;
                result.deferred += 1;
                owe(Owed {
                    effects: Vec::new(),
                    changed,
                });
            }
        }
    }
    Ok(result)
}

/// `completePush`.
fn complete(writer: &Writer, id: &str) -> Result<(), String> {
    writer.write(|transaction| transaction.execute("DELETE FROM outbox WHERE id = ?1", [id]))?;
    Ok(())
}

/// `completePush` and, where there is something to say, the engine's note on the item, in one
/// transaction; the note's effects.
fn complete_with_note(
    writer: &Writer,
    entry: &Entry,
    note: Option<&str>,
) -> Result<Vec<Value>, String> {
    let now = writer.now();
    let id = note.map(|_| writer.new_id());
    writer.write(|transaction| {
        transaction.execute("DELETE FROM outbox WHERE id = ?1", [&entry.id])?;
        match (note, id) {
            (Some(body), Some(id)) => {
                let (_, effects) = crate::ported::items_writes::post_core_comment(
                    transaction,
                    now,
                    id,
                    &entry.item_id,
                    body,
                    None,
                )?;
                Ok(effects)
            }
            _ => Ok(Vec::new()),
        }
    })
}

/// `deferPush`: one more attempt counted, from the row as it is now.
fn defer(writer: &Writer, id: &str, next_attempt_at: i64, error: &str) -> Result<(), String> {
    writer.write(|transaction| {
        transaction.execute(
            "UPDATE outbox SET attempts = attempts + 1, next_attempt_at = ?1, last_error = ?2 WHERE id = ?3",
            rusqlite::params![next_attempt_at, error, id],
        )
    })?;
    Ok(())
}
