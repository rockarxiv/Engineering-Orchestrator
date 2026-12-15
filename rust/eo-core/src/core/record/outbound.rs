//! `record/outbound.ts`: everything written on this machine, on its way to the record (EO-324),
//! as listeners on the core's write announcements.
//!
//! One subscription per bus, and between them every move and every word written here: a drag, a
//! decision on a human step, an agent's result routing, a refusal the supervisor posted, a file.
//! Each becomes a command in `record_commands` the moment the write commits, whether the core
//! made the write (its own announcement) or the backend did (the `effect` line it sent, which the
//! core hears). Asked per write, of the item, whether its record is elsewhere (`linked`).
//!
//! Not queued: a comment that `staysHere` (mirrored from the record, or about this machine's own
//! queue), a mirrored move (which `transitionItem` does not announce), and run events, which the
//! drain sends from the table by `(runId, seq)`.
//!
//! A watch's report (`onWatchWritten`) has no bus in the core yet: its writer is the backend's, so
//! its listener queues it (rust/W7D.md, "The flip", step 4). A side call's cost
//! (`onSideCallRecorded`) is queued by the core's own writer of the row since rust/W8.md LE-2
//! ([`side_call_command`], `CoreDeviceRecord::queue_side_call`), which is the one writer there is.

use std::rc::Rc;

use serde_json::{Value, json};

use super::queue::enqueue_command;
use crate::core::bus::{AssignmentAsked, Bus, Kind, MentionTarget, Subscription};
use crate::core::repo::attachments::get_attachment;
use crate::core::store::comments::{get_comment, list_mentions_for_comment};
use crate::core::store::{Outcome, Store};

/// `OutboundOptions`.
pub struct Outbound {
    pub db: Rc<Store>,
    /// Whether this item's record is elsewhere, asked at the moment of writing.
    pub linked: Rc<dyn Fn(&str) -> bool>,
    /// Called after anything is queued.
    pub on_queued: Option<Rc<dyn Fn()>>,
}

impl Outbound {
    fn queue(&self, commands: &[Value], item_id: &str) -> Outcome<()> {
        if commands.is_empty() {
            return Ok(());
        }
        for command in commands {
            enqueue_command(&self.db, command, item_id, self.db.now())?;
        }
        if let Some(queued) = &self.on_queued {
            queued();
        }
        Ok(())
    }

    fn id(&self) -> String {
        self.db.new_id()
    }
}

/// `queueOutbound(options)`: starts listening; the subscriptions, to cancel.
pub fn queue_outbound(bus: &Bus, outbound: Outbound) -> Vec<Subscription> {
    let outbound = Rc::new(outbound);
    let mut subscriptions = Vec::new();

    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::TransitionApplied, move |announcement| {
        let crate::core::bus::Announcement::TransitionApplied { transition } = announcement else {
            return Ok(());
        };
        let item_id = text(transition, "itemId");
        if !(on.linked)(&item_id) {
            return Ok(());
        }
        let command = transition_command(&on.id(), transition);
        on.queue(&[command], &item_id).map_err(|error| error.0)
    }));

    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::CommentPosted, move |announcement| {
        let crate::core::bus::Announcement::CommentPosted {
            comment_id,
            stays_here,
            ..
        } = announcement
        else {
            return Ok(());
        };
        let comment = get_comment(&on.db, comment_id)
            .map_err(|error| error.0)?
            .ok_or_else(|| format!("the comment {comment_id} is not in the database"))?;
        let item_id = text(&comment, "itemId");
        if !(on.linked)(&item_id) || *stays_here {
            return Ok(());
        }
        let commands = comment_commands(&on, &comment).map_err(|error| error.0)?;
        on.queue(&commands, &item_id).map_err(|error| error.0)
    }));

    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::CommentPinned, move |announcement| {
        let crate::core::bus::Announcement::CommentPinned {
            comment_id,
            item_id,
            pinned,
        } = announcement
        else {
            return Ok(());
        };
        if !(on.linked)(item_id) {
            return Ok(());
        }
        let command = json!({ "kind": "pin", "id": on.id(), "itemId": item_id, "commentId": comment_id, "pinned": pinned });
        on.queue(&[command], item_id).map_err(|error| error.0)
    }));

    // Answered and dismissed mentions (EO-325).
    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::MentionSettled, move |announcement| {
        let crate::core::bus::Announcement::MentionSettled {
            comment_id,
            item_id,
            target_type,
            target_id,
            status,
            addressed_by,
        } = announcement
        else {
            return Ok(());
        };
        if !(on.linked)(item_id) {
            return Ok(());
        }
        let command = json!({
            "kind": "mention",
            "id": on.id(),
            "itemId": item_id,
            "commentId": comment_id,
            "targetType": match target_type { MentionTarget::Human => "human", MentionTarget::Agent => "agent" },
            "targetId": target_id,
            "status": status,
            "addressedBy": addressed_by,
        });
        on.queue(&[command], item_id).map_err(|error| error.0)
    }));

    // Claims and assignments (EO-367): asked rather than done.
    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::AssignmentAsked, move |announcement| {
        let crate::core::bus::Announcement::AssignmentAsked { asked } = announcement else {
            return Ok(());
        };
        let item_id = match asked {
            AssignmentAsked::Claim { item_id, .. }
            | AssignmentAsked::Assign { item_id, .. }
            | AssignmentAsked::Takeover { item_id, .. } => item_id.clone(),
        };
        if !(on.linked)(&item_id) {
            return Ok(());
        }
        let command = assignment_command(&on.id(), asked);
        on.queue(&[command], &item_id).map_err(|error| error.0)
    }));

    // A move to another version of the item's pipeline (EO-567).
    let on = Rc::clone(&outbound);
    subscriptions.push(bus.subscribe(Kind::VersionMoveAsked, move |announcement| {
        let crate::core::bus::Announcement::VersionMoveAsked {
            item_id,
            version,
            comment_id,
            note,
        } = announcement
        else {
            return Ok(());
        };
        if !(on.linked)(item_id) {
            return Ok(());
        }
        let command = json!({ "kind": "rebind", "id": on.id(), "itemId": item_id, "version": version, "commentId": comment_id, "note": note });
        on.queue(&[command], item_id).map_err(|error| error.0)
    }));

    // The item's own files (EO-702), put on it and taken off it.
    let on = Rc::clone(&outbound);
    subscriptions.push(
        bus.subscribe(Kind::ItemAttachmentsChanged, move |announcement| {
            let crate::core::bus::Announcement::ItemAttachmentsChanged {
                item_id,
                added,
                removed,
            } = announcement
            else {
                return Ok(());
            };
            if !added.is_empty() && (on.linked)(item_id) {
                let mut commands = Vec::new();
                for id in added {
                    let Some(file) = on
                        .db
                        .read(|connection| get_attachment(connection, id))
                        .map_err(|error| error.0)?
                    else {
                        continue;
                    };
                    commands.push(json!({
                        "kind": "attachment",
                        "id": on.id(),
                        "itemId": item_id,
                        "commentId": null,
                        "attachmentId": file["id"],
                        "name": file["name"],
                        "mimeType": file["mimeType"],
                        "size": file["size"],
                        "dataBase64": "",
                    }));
                }
                on.queue(&commands, item_id).map_err(|error| error.0)?;
            }
            for file in removed {
                let file_item = text(file, "itemId");
                if !(on.linked)(&file_item) {
                    continue;
                }
                let command = json!({
                    "kind": "attachmentRemoval",
                    "id": on.id(),
                    "itemId": file_item,
                    "attachmentId": file["id"],
                    "name": file["name"],
                    "mimeType": file["mimeType"],
                });
                on.queue(&[command], &file_item).map_err(|error| error.0)?;
            }
            Ok(())
        }),
    );

    subscriptions
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

/// `transitionCommand(transition)`: `fromStepId` off the audit row, which is the claim the record
/// checks; `transitionId` the move's own id, written on both sides.
fn transition_command(id: &str, transition: &Value) -> Value {
    json!({
        "kind": "transition",
        "id": id,
        "transitionId": field(transition, "id"),
        "itemId": field(transition, "itemId"),
        "fromStepId": field(transition, "fromStepId"),
        "toStepId": field(transition, "toStepId"),
        "toPipelineId": field(transition, "toPipelineId"),
        "actor": field(transition, "actor"),
        "runId": field(transition, "runId"),
        "reason": field(transition, "reason"),
        "resultKey": field(transition, "resultKey"),
    })
}

/// `sideCallCommand(call, itemId)`: a side call, as the row the record writes from it (EO-514).
/// `call` is the row as `recordSideCall` holds it; a field it does not have is left out, as
/// `JSON.stringify` leaves out `undefined`.
pub fn side_call_command(id: &str, call: &Value, item_id: &str) -> Value {
    let mut command = serde_json::Map::new();
    command.insert("kind".into(), json!("sideCall"));
    command.insert("id".into(), json!(id));
    command.insert("itemId".into(), json!(item_id));
    if let Some(side_call_id) = call.get("id") {
        command.insert("sideCallId".into(), side_call_id.clone());
    }
    for key in [
        "purpose",
        "runId",
        "backend",
        "model",
        "tokensIn",
        "tokensOut",
        "costMicrocents",
        "startedAt",
        "durationMs",
        "outcome",
        "reason",
        "cacheReadTokens",
        "cacheWriteTokens",
        "forkMode",
        "forkFallbackReason",
    ] {
        if let Some(value) = call.get(key) {
            command.insert(key.into(), value.clone());
        }
    }
    Value::Object(command)
}

/// `assignmentCommand(asked)`.
fn assignment_command(id: &str, asked: &AssignmentAsked) -> Value {
    match asked {
        AssignmentAsked::Claim {
            item_id,
            comment_id,
        } => json!({ "kind": "claim", "id": id, "itemId": item_id, "commentId": comment_id }),
        AssignmentAsked::Assign {
            item_id,
            person_id,
            comment_id,
        } => {
            json!({ "kind": "assign", "id": id, "itemId": item_id, "personId": person_id, "commentId": comment_id })
        }
        AssignmentAsked::Takeover {
            item_id,
            from_person_id,
            comment_id,
        } => {
            json!({ "kind": "takeover", "id": id, "itemId": item_id, "fromPersonId": from_person_id, "commentId": comment_id })
        }
    }
}

/// `commentCommands(db, comment)`: the comment, then one command per file on it, in that order,
/// since the record refuses a file whose comment it has never heard of.
fn comment_commands(on: &Outbound, comment: &Value) -> Outcome<Vec<Value>> {
    let files = comment
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let comment_id = text(comment, "id");
    let mut commands = vec![json!({
        "kind": "comment",
        "id": on.id(),
        "itemId": field(comment, "itemId"),
        "commentId": comment_id,
        "authorType": field(comment, "authorType"),
        "authorId": field(comment, "authorId"),
        "runId": field(comment, "runId"),
        "parentId": field(comment, "parentId"),
        "body": field(comment, "body"),
        "kindOfComment": field(comment, "kind"),
        "options": field(comment, "options"),
        "mentions": mentions_of(&on.db, &comment_id)?,
        "pinned": field(comment, "pinned"),
        "attachments": files.iter().map(|file| json!({
            "id": field(file, "id"),
            "name": field(file, "name"),
            "mimeType": field(file, "mimeType"),
            "size": field(file, "size"),
        })).collect::<Vec<_>>(),
        "createdAt": field(comment, "createdAt"),
    })];
    for file in &files {
        commands.push(json!({
            "kind": "attachment",
            "id": on.id(),
            "itemId": field(comment, "itemId"),
            "commentId": comment_id,
            "attachmentId": field(file, "id"),
            "name": field(file, "name"),
            "mimeType": field(file, "mimeType"),
            "size": field(file, "size"),
            "dataBase64": "",
        }));
    }
    Ok(commands)
}

/// `mentionsOf(db, commentId)`: the mention rows a comment was written with, as targets, each
/// with whether it is still waiting.
fn mentions_of(db: &Store, comment_id: &str) -> Outcome<Value> {
    let mut targets = Vec::new();
    for mention in list_mentions_for_comment(db, comment_id)?
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let status = field(&mention, "status");
        let addressed_by = field(&mention, "addressedBy");
        if mention["targetType"] == json!("human") {
            targets.push(json!({ "type": "human", "personId": field(&mention, "targetId"), "status": status, "addressedBy": addressed_by }));
        } else if !mention["targetId"].is_null() {
            targets.push(json!({ "type": "agent", "agentId": field(&mention, "targetId"), "status": status, "addressedBy": addressed_by }));
        }
    }
    Ok(Value::Array(targets))
}

#[cfg(test)]
mod tests {
    //! What each write announced becomes on the queue, command for command as `outbound.ts`
    //! builds it (the comment and the move are held to the TypeScript by the organisation
    //! scenarios; these are the rest).

    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::{Outbound, queue_outbound};
    use crate::core::bus::{Announcement, AssignmentAsked, Bus, MentionTarget, Relay};
    use crate::core::owns::RustOwns;
    use crate::core::store::{Announce, Recorder, Store};
    use crate::core::{ManualClock, Sequential};
    use crate::ported::write::{Asked, Pusher, Writer};

    struct Nowhere;

    impl Pusher for Nowhere {
        fn push(&self, _: &str, _: Value) {}
        fn effect(&self, _: Value) {}
        fn ask(&self, question: &str, _: Value) -> Asked {
            panic!("{question} was asked")
        }
        fn forward(&self, request: crate::router::Request) -> crate::router::Answer {
            panic!("{} was handed back", request.channel)
        }
    }

    struct Dropped;

    impl Relay for Dropped {
        fn effect(&self, _: Value) {}
    }

    const LINKED: &str = "i-linked";
    const KEPT: &str = "i-kept";

    fn queued(store: &Store) -> Vec<Value> {
        store
            .read(|connection| {
                let mut statement = connection.prepare(
                    "SELECT item_id, payload FROM record_commands ORDER BY created_at, rowid",
                )?;
                let rows = statement.query_map([], |row| {
                    let item: String = row.get(0)?;
                    let payload: String = row.get(1)?;
                    Ok((item, payload))
                })?;
                let mut out = Vec::new();
                for row in rows {
                    let (item, payload) = row?;
                    let mut command: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
                    if let Some(fields) = command.as_object_mut() {
                        fields.remove("id");
                    }
                    out.push(json!({ "itemId": item, "command": command }));
                }
                Ok(out)
            })
            .expect("the queue")
    }

    #[test]
    fn every_announced_write_on_an_item_the_record_owns_is_queued_as_outbound_ts_builds_it() {
        let connection = rusqlite::Connection::open_in_memory().expect("a database");
        connection
            .execute_batch(
                "CREATE TABLE record_commands (id TEXT PRIMARY KEY, kind TEXT NOT NULL, item_id TEXT NOT NULL, payload TEXT NOT NULL, \
                   created_at INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT);
                 CREATE TABLE comments (id TEXT PRIMARY KEY, item_id TEXT NOT NULL, author_type TEXT NOT NULL, author_id TEXT, run_id TEXT, \
                   parent_id TEXT, body TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'note', options TEXT, attachments TEXT NOT NULL DEFAULT '[]', \
                   pinned INTEGER NOT NULL DEFAULT 0, pinned_at INTEGER, created_at INTEGER NOT NULL);
                 CREATE TABLE jira_comment_links (comment_id TEXT PRIMARY KEY, jira_comment_id TEXT NOT NULL);
                 CREATE TABLE comment_mentions (comment_id TEXT NOT NULL, target_type TEXT NOT NULL, target_id TEXT, \
                   status TEXT NOT NULL DEFAULT 'open', addressed_by TEXT, settled_at INTEGER);
                 CREATE TABLE attachments (id TEXT PRIMARY KEY, item_id TEXT NOT NULL, comment_id TEXT, storage_path TEXT NOT NULL, name TEXT NOT NULL, \
                   mime_type TEXT NOT NULL, size INTEGER NOT NULL, managed INTEGER NOT NULL DEFAULT 1, jira_sync_error TEXT, created_at INTEGER NOT NULL);
                 CREATE TABLE jira_attachment_links (attachment_id TEXT PRIMARY KEY, jira_attachment_id TEXT NOT NULL);
                 INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, pinned, created_at) \
                   VALUES ('c1', 'i-linked', 'human', NULL, NULL, NULL, 'Look @reviewer', 'question', '[\"Yes\",\"No\"]', 1, 7), \
                          ('c2', 'i-kept', 'human', NULL, NULL, NULL, 'Mine', 'note', NULL, 0, 8);
                 INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) \
                   VALUES ('c1', 'agent', 'a1', 'open', NULL), ('c1', 'human', 'p1', 'open', NULL), ('c1', 'agent', NULL, 'open', NULL);
                 INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at) \
                   VALUES ('f1', 'i-linked', 'c1', '/f/1', 'shot.png', 'image/png', 12, 1, 7), \
                          ('f2', 'i-linked', NULL, '/f/2', 'spec.pdf', 'application/pdf', 30, 1, 9);",
            )
            .expect("the tables");
        let clock = Arc::new(ManualClock::new(100));
        let writer =
            Writer::from_connection(connection, Arc::clone(&clock) as _, Arc::new(Nowhere))
                .expect("a writer")
                .with_ids(Arc::new(Sequential::new(Arc::clone(&clock) as _)));
        let store = Rc::new(Store::new(
            Arc::new(writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let bus = Bus::new(RustOwns::of(["core"]), Arc::new(Dropped));
        let told = Rc::new(Cell::new(0));
        let counted = Rc::clone(&told);
        let _listening = queue_outbound(
            &bus,
            Outbound {
                db: Rc::clone(&store),
                linked: Rc::new(|item_id: &str| item_id == LINKED),
                on_queued: Some(Rc::new(move || counted.set(counted.get() + 1))),
            },
        );

        for item_id in [LINKED, KEPT] {
            bus.heard(&Announcement::CommentPinned {
                comment_id: "c1".into(),
                item_id: item_id.into(),
                pinned: true,
            });
            bus.heard(&Announcement::MentionSettled {
                comment_id: "c1".into(),
                item_id: item_id.into(),
                target_type: MentionTarget::Human,
                target_id: None,
                status: "answered".into(),
                addressed_by: Some("c9".into()),
            });
            bus.heard(&Announcement::AssignmentAsked {
                asked: AssignmentAsked::Takeover {
                    item_id: item_id.into(),
                    from_person_id: "p2".into(),
                    comment_id: "c1".into(),
                },
            });
            bus.heard(&Announcement::VersionMoveAsked {
                item_id: item_id.into(),
                version: 3,
                comment_id: "c1".into(),
                note: "why".into(),
            });
        }
        bus.heard(&Announcement::CommentPosted {
            comment_id: "c1".into(),
            stays_here: false,
            ends_run: false,
        });
        // Mirrored from the record, or about this machine's own queue: not sent back.
        bus.heard(&Announcement::CommentPosted {
            comment_id: "c1".into(),
            stays_here: true,
            ends_run: false,
        });
        bus.heard(&Announcement::CommentPosted {
            comment_id: "c2".into(),
            stays_here: false,
            ends_run: false,
        });
        bus.heard(&Announcement::AssignmentAsked {
            asked: AssignmentAsked::Claim {
                item_id: LINKED.into(),
                comment_id: "c1".into(),
            },
        });
        bus.heard(&Announcement::AssignmentAsked {
            asked: AssignmentAsked::Assign {
                item_id: LINKED.into(),
                person_id: "p3".into(),
                comment_id: "c1".into(),
            },
        });
        bus.heard(&Announcement::ItemAttachmentsChanged {
            item_id: LINKED.into(),
            added: vec!["f2".into(), "gone".into()],
            removed: vec![
                json!({ "id": "f3", "itemId": LINKED, "name": "old.txt", "mimeType": "text/plain" }),
                json!({ "id": "f4", "itemId": KEPT, "name": "mine.txt", "mimeType": "text/plain" }),
            ],
        });
        bus.heard(&Announcement::TransitionApplied {
            transition: json!({
                "id": "t1", "itemId": LINKED, "fromStepId": "todo", "toStepId": "done", "actor": "human",
                "runId": null, "reason": "decided Approve", "ts": 5, "toPipelineId": "default",
            }),
        });

        let comment = json!({
            "kind": "comment", "itemId": LINKED, "commentId": "c1", "authorType": "human", "authorId": null,
            "runId": null, "parentId": null, "body": "Look @reviewer", "kindOfComment": "question",
            "options": ["Yes", "No"],
            "mentions": [
                { "type": "agent", "agentId": "a1", "status": "open", "addressedBy": null },
                { "type": "human", "personId": "p1", "status": "open", "addressedBy": null },
            ],
            "pinned": true,
            "attachments": [{ "id": "f1", "name": "shot.png", "mimeType": "image/png", "size": 12 }],
            "createdAt": 7,
        });
        let expected: Vec<Value> = [
            json!({ "kind": "pin", "itemId": LINKED, "commentId": "c1", "pinned": true }),
            json!({ "kind": "mention", "itemId": LINKED, "commentId": "c1", "targetType": "human", "targetId": null, "status": "answered", "addressedBy": "c9" }),
            json!({ "kind": "takeover", "itemId": LINKED, "fromPersonId": "p2", "commentId": "c1" }),
            json!({ "kind": "rebind", "itemId": LINKED, "version": 3, "commentId": "c1", "note": "why" }),
            comment,
            json!({ "kind": "attachment", "itemId": LINKED, "commentId": "c1", "attachmentId": "f1", "name": "shot.png", "mimeType": "image/png", "size": 12, "dataBase64": "" }),
            json!({ "kind": "claim", "itemId": LINKED, "commentId": "c1" }),
            json!({ "kind": "assign", "itemId": LINKED, "personId": "p3", "commentId": "c1" }),
            json!({ "kind": "attachment", "itemId": LINKED, "commentId": null, "attachmentId": "f2", "name": "spec.pdf", "mimeType": "application/pdf", "size": 30, "dataBase64": "" }),
            json!({ "kind": "attachmentRemoval", "itemId": LINKED, "attachmentId": "f3", "name": "old.txt", "mimeType": "text/plain" }),
            json!({
                "kind": "transition", "transitionId": "t1", "itemId": LINKED, "fromStepId": "todo", "toStepId": "done",
                "toPipelineId": "default", "actor": "human", "runId": null, "reason": "decided Approve", "resultKey": null,
            }),
        ]
        .into_iter()
        .map(|command| json!({ "itemId": LINKED, "command": command }))
        .collect();
        assert_eq!(queued(&store), expected);
        // Once per write that queued anything.
        assert_eq!(told.get(), 10);
    }
}
