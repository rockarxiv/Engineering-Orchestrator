//! The developer pack's Jira (`apps/desktop/src/main/packs/developer/jira`, rust/W8.md P4): the
//! client, the outbox's Jira channel and the pull, which the core runs on its outbound loops
//! through [`eo_core::pack::Pack::outbound`] (W2 wrote them into the core; they are the pack's
//! now, and the core names neither); the `jira:*` and `jiraConnections:*` channels; what deleting
//! an item asks of Jira (`items.deleteJiraIssue`); and the legacy tokens' move at start.
//!
//! The loops run wherever the core owns `outbound`, as W2's did: the pack is compiled into every
//! composition, and which process sends to Jira is `outbound`'s to decide, not `pack-developer`'s.
//! The channels and `items.deleteJiraIssue` are the Rust pack's under `pack-developer`, as every
//! other contribution is.

pub mod channels;
pub mod client;
pub mod connection;
pub mod credentials;
pub mod edit;
pub mod import;
pub mod pull;
pub mod sender;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use eo_core::core::outbound::drain::{ChannelSender, Owed};
use eo_core::pack::{OutboundContext, PackLoop, PackOutbound};
use eo_core::ported::store::Store;
use eo_core::ported::write::Writer;
use serde_json::{Value, json};

use client::Http;
use credentials::Credentials;

/// The outbox channel the pack sends (`OutboxChannel`'s `jira`).
pub const CHANNEL: &str = "jira";

/// The pull's loop, kicked by `core.jira.kick` where an attach would have kicked the backend's
/// schedule (`requestJiraPullDrain`).
pub const PULL_LOOP: &str = "jira";

/// The pull's tick (`startJiraPull`'s `intervalMs`).
pub const PULL_EVERY: Duration = Duration::from_secs(60);

/// `Pack::outbound` for the developer pack: the Jira sender for the core's drain, and the pull.
pub fn outbound(context: OutboundContext) -> Result<PackOutbound, String> {
    let http = Rc::new(Http::new()?);
    let credentials = Rc::new(Credentials::at(&context.user_data, &context.keychain));
    // Where the keychain is first read once the window is up (EO-793), as `startMain`'s
    // `settleLegacyJiraTokens` waited for it.
    if let Err(error) = settle_legacy_tokens(&context.store, &context.writer, &credentials) {
        eprintln!("[eo] the old Jira tokens could not be moved: {error}");
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let sender = Rc::new(sender::JiraSender {
        store: Arc::clone(&context.store),
        writer: Arc::clone(&context.writer),
        http: Rc::clone(&http),
        credentials: Rc::clone(&credentials),
        cwd: cwd.clone(),
    }) as Rc<dyn ChannelSender>;
    let puller = Rc::new(Pulling {
        store: context.store,
        writer: context.writer,
        http,
        credentials,
        attachments: context.user_data.join("attachments"),
        cwd,
        owe: context.owe,
        last_pull_at: Cell::new(0),
    });
    Ok(PackOutbound {
        senders: vec![(CHANNEL, sender)],
        loops: vec![PackLoop {
            name: PULL_LOOP,
            every: PULL_EVERY,
            tick: Rc::new(move || {
                let puller = Rc::clone(&puller);
                Box::pin(async move { puller.tick().await })
            }),
        }],
    })
}

/// `Pack::item_work`'s `items.deleteJiraIssue` (`itemWorkDoors`' Jira door), answered here where a
/// supervisor is installed on this thread (under `pack-developer`), and by Node's pack otherwise.
pub fn delete_jira_issue(
    node: &dyn eo_core::core::supervisor::seams::Pack,
    args: Value,
) -> eo_core::pack::Answered {
    let Some(store) = eo_core::pack::supervisor_store() else {
        return node.call("items", "deleteJiraIssue", args, None);
    };
    Box::pin(async move {
        // `String(projectId)`, `String(jiraKey)`.
        let project_id = client::js_string(&args["projectId"]);
        let jira_key = client::js_string(&args["jiraKey"]);
        channels::delete_jira_issue(&store, &project_id, &jira_key).await
    })
}

/// `Pack::item_work`'s `items.deleteJiraComment` (W8 C2), answered as `items.deleteJiraIssue` is.
pub fn delete_jira_comment(
    node: &dyn eo_core::core::supervisor::seams::Pack,
    args: Value,
) -> eo_core::pack::Answered {
    let Some(store) = eo_core::pack::supervisor_store() else {
        return node.call("items", "deleteJiraComment", args, None);
    };
    Box::pin(async move {
        // `String(projectId)`, `String(jiraKey)`, `String(jiraCommentId)`.
        let project_id = client::js_string(&args["projectId"]);
        let jira_key = client::js_string(&args["jiraKey"]);
        let comment_id = client::js_string(&args["jiraCommentId"]);
        channels::delete_jira_comment(&store, &project_id, &jira_key, &comment_id).await
    })
}

/// The setting migration 0072 wrote: which repository's token file belongs to which connection.
pub const LEGACY_TOKEN_OWNERS: &str = "jira.legacyTokenOwners";

/// `legacyJiraTokenOwners(db)`: the pairs, each with both ids, whatever else the setting holds.
pub fn legacy_token_owners(setting: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Array(entries)) = setting else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
            };
            Some((text("repositoryId")?, text("connectionId")?))
        })
        .collect()
}

/// `settleLegacyJiraTokens` (`startMain`, KAN-22): the tokens repositories held moved onto their
/// connections, and the record of the pairing forgotten once no repository's file is left.
pub fn settle_legacy_tokens(
    store: &Store,
    writer: &Writer,
    credentials: &Credentials,
) -> Result<(), String> {
    let owners = legacy_token_owners(store.setting(LEGACY_TOKEN_OWNERS)?.as_ref());
    if owners.is_empty() {
        return Ok(());
    }
    let moved = credentials.rekey(&owners)?;
    if moved > 0 {
        eprintln!("[eo] moved {moved} Jira token(s) onto their connections");
    }
    for (repository, _) in &owners {
        if credentials.has(repository)? {
            return Ok(());
        }
    }
    writer.write(|transaction| {
        transaction.execute(
            "DELETE FROM app_settings WHERE key = ?1",
            [LEGACY_TOKEN_OWNERS],
        )
    })?;
    Ok(())
}

/// What the pull's ticks hold between them.
struct Pulling {
    store: Arc<Store>,
    writer: Arc<Writer>,
    http: Rc<Http>,
    credentials: Rc<Credentials>,
    /// `<userData>/attachments`, the backend's `AttachmentStorage` root.
    attachments: PathBuf,
    cwd: PathBuf,
    owe: Rc<dyn Fn(Owed)>,
    /// When the pull last swept every project (`lastPullAt`).
    last_pull_at: Cell<i64>,
}

impl Pulling {
    /// One tick of the Jira pull (`startJiraPull`'s `tick`), logged as the backend logs it.
    async fn tick(&self) {
        let owe = |owed: Owed| (self.owe)(owed);
        let puller = pull::Puller {
            store: Rows::Store(&self.store),
            writer: &self.writer,
            http: &self.http,
            credentials: &self.credentials,
            attachments: &self.attachments,
            cwd: &self.cwd,
            owe: &owe,
        };
        match puller.tick(&self.last_pull_at).await {
            Ok(None) => {}
            Ok(Some(result)) => {
                if result.comments > 0 || result.edits > 0 || result.attachments > 0 {
                    eprintln!(
                        "[eo] pulled {} comment(s), {} edit(s), and {} attachment change(s) from Jira",
                        result.comments, result.edits, result.attachments
                    );
                    // `onPulled`.
                    self.writer.push("items:changed", json!({}));
                }
                if let Some(problem) = result.problem {
                    eprintln!("[eo] Jira sync: {problem}");
                }
            }
            Err(error) => eprintln!("[eo] Jira sync failed: {error}"),
        }
    }
}

/// Where the pack's Jira reads rows: the outbound loops' read-only store, or the write
/// connection a channel's store holds (`core::store`), whose reads sit between its writes.
#[derive(Clone, Copy)]
pub enum Rows<'a> {
    Store(&'a Store),
    Writer(&'a Writer),
}

impl Rows<'_> {
    pub fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        match self {
            Rows::Store(store) => store.read(read),
            Rows::Writer(writer) => writer.read(read),
        }
    }

    /// `getSetting(db, key, fallback)` before the fallback: the stored JSON, or `None`.
    pub fn setting(&self, key: &str) -> Result<Option<Value>, String> {
        match self {
            Rows::Store(store) => store.setting(key),
            Rows::Writer(writer) => {
                writer.read(|connection| eo_core::ported::store::setting_in(connection, key))
            }
        }
    }
}

/// A JSON value's text, or empty.
pub(crate) fn text_of(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_owned()
}
