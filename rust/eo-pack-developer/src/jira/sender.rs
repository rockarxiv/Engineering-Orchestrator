//! The outbox's Jira channel (`packs/developer/jira/sender.ts`) and the connection every Jira
//! call is made through (`connection.ts`'s `jiraFor`): what the core's drain
//! (`eo_core::core::outbound::drain`) sends with, contributed by the pack (rust/W8.md P4).
//!
//! The rule for every mixed step (rust/CORE.md §2): the backend writes the same rows (it queues
//! pushes inside its own writes, and `jira:outbox`, a disconnect's discard and `jira:*`'s binding
//! saves are each in one `db.transaction`), so each write here — a link or a note, a binding's
//! transition fields — is one `BEGIN IMMEDIATE` transaction that reads what it changes. Between
//! them is the network, as between the TypeScript's.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use eo_core::core::outbound::drain::{ChannelSender, Entry, Outcome};
use eo_core::core::supervisor::seams::LocalFuture;
use eo_core::ported::js;
use eo_core::ported::store::Store;
use eo_core::ported::write::Writer;
use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

use super::client::{self, Http, JiraError};
use super::connection::{Bound, jira_for_workspace, save_binding};
use super::credentials::Credentials;

/// `MAX_JIRA_COMMENT_CHARS`.
const MAX_JIRA_COMMENT_CHARS: usize = 30_000;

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

/// `createJiraSender(context, onSettled)`: the Jira channel, as the core's drain holds it.
pub struct JiraSender {
    pub store: Arc<Store>,
    pub writer: Arc<Writer>,
    pub http: Rc<Http>,
    pub credentials: Rc<Credentials>,
    /// Where an attachment's relative `storage_path` is read from: the backend's own cwd.
    pub cwd: PathBuf,
}

impl ChannelSender for JiraSender {
    fn send(self: Rc<Self>, entry: Entry) -> LocalFuture<Result<Outcome, String>> {
        Box::pin(async move {
            let sender = Sender {
                store: super::Rows::Store(&self.store),
                writer: &self.writer,
                http: &self.http,
                credentials: &self.credentials,
                cwd: &self.cwd,
            };
            sender.send(&entry).await
        })
    }

    fn describe(&self, entry: &Entry) -> String {
        describe(&entry.kind).to_owned()
    }

    fn gave_up_note(&self, _entry: &Entry) -> String {
        GAVE_UP_NOTE.to_owned()
    }

    /// `onSettled(itemId)` for a file's upload or deletion: the item's files changed.
    fn settled(&self, entry: &Entry) -> Option<String> {
        let files = entry.kind == "attachment_upload" || entry.kind == "attachment_delete";
        files.then(|| entry.item_id.clone())
    }
}

/// One send, over what [`JiraSender`] holds.
pub struct Sender<'a> {
    pub store: super::Rows<'a>,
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
                        && !super::connection::ALWAYS_SENT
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
