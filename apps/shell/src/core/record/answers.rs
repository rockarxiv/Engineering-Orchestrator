//! What the remote record and the drain ask by name (`remote_record::ASKS`, `drain::ASKS`),
//! answered in a live run: S12b's ports in this module, then W7a/S3's repo
//! ([`crate::core::repo::answer`]), and a throw naming the function and its slice for what no
//! slice has ported yet, which the tick reports and carries on from rather than the core
//! panicking (a pass that reaches one stops where the TypeScript would have done the rest).

use rusqlite::Connection;
use serde_json::{Value, json};

use super::record_role::RecordRole;
use super::remote_record::js_text;
use super::{queue, replica, step_agents_here, sync_status};
use crate::core::store::{Outcome, Store, Thrown, run_events, runs};
use crate::core::unported::{Unported, is_undefined};

/// The names no slice answers yet, and whose they are: each throws, said.
pub const UNANSWERED: &[(&str, &str)] = &[
    (
        "openMessageOf",
        "messages/messages.ts, with the messages channels (S13)",
    ),
    (
        "itemTypeViewOf",
        "ipc/itemTypeCommands.ts, with the item type channels (S13)",
    ),
    ("recordAssistBoard", "roles/assist.ts (S11)"),
    ("memoryScopeProjectId", "db/repos/memoriesRepo.ts (S10a)"),
    ("supersedeProblem", "db/repos/memoriesRepo.ts (S10a)"),
    ("writeArrivedMemory", "db/repos/memoriesRepo.ts (S10a)"),
    (
        "listConsolidations",
        "db/repos/consolidationsRepo.ts (S10a)",
    ),
    ("skillVersionOf", "db/repos/skillsRepo.ts (S10b)"),
    ("getSkill", "db/repos/skillsRepo.ts (S10b)"),
    ("upsertReplicaSkill", "db/repos/skillsRepo.ts (S10b)"),
    ("holdSkillCopy", "db/repos/skillsRepo.ts (S10b)"),
    (
        "upsertReplicaProjectAgent",
        "db/repos/projectMoveRepo.ts with agentsRepo's replica writes (S12c)",
    ),
    (
        "attachArrivedTools",
        "db/repos/agentAttachmentsRepo.ts (S12c)",
    ),
    (
        "getAgentAttachments",
        "db/repos/agentAttachmentsRepo.ts (S12c)",
    ),
    ("publishSection", "db/repos/publishedSectionsRepo.ts (S12c)"),
    ("applySectionDocument", "managed/configuration.ts (S12c)"),
];

/// The record's answers over one database.
pub struct RecordAnswers<'a> {
    pub db: &'a Store,
    pub role: RecordRole,
}

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    js_text(arg(args, index))
}

/// An argument where it was given, `fallback` where it was `undefined`.
fn or_default(args: &[Value], index: usize, fallback: Value) -> Value {
    match args.get(index) {
        None => fallback,
        Some(given) if is_undefined(given) => fallback,
        Some(given) => given.clone(),
    }
}

fn nothing(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| eo_js::undefined_value())
}

impl RecordAnswers<'_> {
    fn now(&self, args: &[Value], index: usize) -> Value {
        or_default(args, index, json!(self.db.now()))
    }

    /// `isReplica(db, itemId)` inside a write: the link asked before it began.
    fn is_replica(&self) -> impl Fn(&Connection, &str) -> rusqlite::Result<bool> + use<> {
        let is_the_record = self.role.is_the_record;
        let linked = (self.role.linked)();
        move |connection, item_id| {
            super::record_role::owned_on(connection, is_the_record, linked, item_id)
        }
    }

    /// S12b's own: `Some` for a name this module answers.
    fn own(&self, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
        let db = self.db;
        Some(match function {
            // syncStatus.ts
            "markOnline" => sync_status::mark_online(db).map(Value::Bool),
            "markOffline" => {
                sync_status::mark_offline(db, arg(args, 0), arg(args, 1)).map(Value::Bool)
            }
            // stepAgentsHere.ts
            "noticeOfferedAgentMissing" => step_agents_here::notice_offered_agent_missing(
                db,
                arg(args, 0),
                arg(args, 1),
                &self.now(args, 2),
            )
            .map(Value::Bool),
            "noticeMissingStepAgents" => {
                step_agents_here::notice_missing_step_agents(db, arg(args, 0), &self.now(args, 1))
                    .map(Value::Bool)
            }
            "settleMissingStepAgents" => {
                step_agents_here::settle_missing_step_agents(db, &self.now(args, 0))
                    .map(Value::Bool)
            }
            // stepAuthority.ts
            "isDecision" => Ok(Value::Bool(
                arg(args, 0)
                    .as_str()
                    .is_some_and(|reason| reason.starts_with("decided ")),
            )),
            // identity/viewer.ts
            "signedInPersonId" => db
                .read(crate::core::jobs::rows::signed_in_person_id)
                .map(Value::String),
            // recordCommandsRepo.ts
            "unreadableCommandIds" => {
                queue::unreadable_command_ids(db, &or_default(args, 0, json!(200)))
            }
            "itemOfCommand" => queue::item_of_command(db, &text(args, 0)),
            "forgetCommands" => nothing(queue::forget_commands(db, arg(args, 0))),
            "pendingCommands" => queue::pending_commands(db, &or_default(args, 0, json!(200))),
            "recordSendFailure" => {
                nothing(queue::record_send_failure(db, arg(args, 0), arg(args, 1)))
            }
            "hasQueuedWatch" => {
                queue::has_queued_watch(db, &text(args, 0), arg(args, 1)).map(Value::Bool)
            }
            // recordPendingRepo.ts
            "remember" => nothing(queue::remember(
                db,
                &text(args, 0),
                arg(args, 1),
                arg(args, 2),
                arg(args, 3),
                arg(args, 4),
            )),
            "rememberLatest" => nothing(queue::remember_latest(
                db,
                &text(args, 0),
                arg(args, 1),
                arg(args, 2),
                arg(args, 3),
                arg(args, 4),
            )),
            "pending" => queue::pending(db, &text(args, 0), &or_default(args, 1, json!(200))),
            "pendingWithKeyPrefix" => {
                queue::pending_with_key_prefix(db, &text(args, 0), &text(args, 1))
            }
            "settled" => nothing(queue::settled(db, arg(args, 0))),
            "triedAgain" => nothing(queue::tried_again(db, arg(args, 0))),
            "forgetPendingMessagesOf" => queue::forget_pending_messages_of(db, arg(args, 0)),
            // recordBackfillsRepo.ts
            "wantBackfill" => nothing(queue::want_backfill(
                db,
                arg(args, 0),
                arg(args, 1),
                arg(args, 2),
            )),
            "backfillsOutstanding" => {
                queue::backfills_outstanding(db, &or_default(args, 0, json!(20)))
            }
            "rememberBackfill" => nothing(queue::remember_backfill(db, arg(args, 0), arg(args, 1))),
            "backfillDone" => nothing(queue::backfill_done(db, arg(args, 0), arg(args, 1))),
            // runEventsRepo.ts, runsRepo.ts (W7a's store)
            "listRunEventsFrom" => {
                list_run_events_from(db, &text(args, 0), arg(args, 1), arg(args, 2))
            }
            "hasOwnRunEventsAfter" => {
                has_own_run_events_after(db, &text(args, 0), arg(args, 1)).map(Value::Bool)
            }
            "appendSyncedRunEvents" => run_events::append_synced_run_events(
                db,
                &text(args, 0),
                &text(args, 1),
                arg(args, 2),
            )
            .map(Value::from),
            "markRunSynced" => nothing(runs::mark_run_synced(
                db,
                &text(args, 0),
                arg(args, 1),
                arg(args, 2),
            )),
            "runSyncBookmark" => runs::run_sync_bookmark(db, &text(args, 0))
                .map(|found| found.unwrap_or_else(eo_js::undefined_value)),
            "attributeMirroredRun" => {
                runs::attribute_mirrored_run(db, &text(args, 0), &text(args, 1)).map(Value::Bool)
            }
            // The replica's writers.
            "upsertReplicaProject" => replica::upsert_replica_project(db, arg(args, 0)),
            "upsertReplicaItemType" => replica::upsert_replica_item_type(db, arg(args, 0)),
            "getItemType" => db
                .read(|connection| replica::get_item_type(connection, &text(args, 0)))
                .map(|found| found.unwrap_or_else(eo_js::undefined_value)),
            "upsertReplicaItem" => {
                replica::upsert_replica_item(db, arg(args, 0), &self.is_replica())
            }
            "setReplicaAssignee" => nothing(replica::set_replica_assignee(
                db,
                arg(args, 0),
                arg(args, 1),
            )),
            "upsertReplicaPipeline" => replica::upsert_replica_pipeline(db, arg(args, 0)),
            "heldByTheRecord" => db
                .read(|connection| replica::held_by_the_record(connection, &text(args, 0)))
                .map(Value::Bool),
            "retireObsoleteHold" => {
                replica::retire_obsolete_hold(db, &text(args, 0), &self.now(args, 1))
                    .map(Value::Bool)
            }
            "recordStampOf" => {
                db.read(|connection| replica::record_stamp_of(connection, &text(args, 0)))
            }
            "mirrorItemWatch" => replica::mirror_item_watch(db, arg(args, 0)).map(Value::Bool),
            "attachmentWasRemoved" => db
                .read(|connection| replica::attachment_was_removed(connection, &text(args, 0)))
                .map(Value::Bool),
            "forgetAttachmentRemoval" => {
                nothing(replica::forget_attachment_removal(db, &text(args, 0)))
            }
            "noteAttachmentRemoved" => nothing(replica::note_attachment_removed(
                db,
                arg(args, 0),
                arg(args, 1),
                arg(args, 2),
            )),
            "removeItemAttachment" => {
                replica::remove_item_attachment(db, &text(args, 0), &or_default(args, 1, json!({})))
            }
            "insertAttachments" => nothing(replica::insert_attachments(db, arg(args, 0))),
            "memoryWaitingFor" => replica::memory_waiting_for(db, arg(args, 0)),
            "copyRecordMemories" => copy_record_memories(self, arg(args, 0)),
            "releaseHeldSkillCopies" => replica::release_held_skill_copies(db),
            "tellHeldSkillCopies" => replica::tell_held_skill_copies(db),
            _ => return None,
        })
    }
}

/// `listRunEventsFrom(db, runId, fromSeq, limit)`.
fn list_run_events_from(db: &Store, run_id: &str, from: &Value, limit: &Value) -> Outcome<Value> {
    use crate::core::store::sql::{all, bind, bound, js, json_column};
    db.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                "SELECT run_id, seq, ts, type, payload FROM run_events WHERE (run_events.run_id = ?1 AND run_events.seq >= ?2) \
                 ORDER BY run_events.seq ASC LIMIT ?3",
                &[bound(run_id), bind(from), bind(limit)],
            )?
            .iter()
            .map(|row| {
                Ok(json!({
                    "runId": js(&row[0]),
                    "seq": js(&row[1]),
                    "ts": js(&row[2]),
                    "type": js(&row[3]),
                    "payload": json_column(&row[4], "run_events.payload")?,
                }))
            })
            .collect::<rusqlite::Result<Vec<_>>>()?,
        ))
    })
}

/// `hasOwnRunEventsAfter(db, runId, afterSeq)`: a line this device wrote past the bookmark.
fn has_own_run_events_after(db: &Store, run_id: &str, after: &Value) -> Outcome<bool> {
    use crate::core::store::sql::{bind, bound, first};
    db.read(|connection| {
        Ok(first(
            connection,
            "SELECT seq FROM run_events WHERE (run_events.run_id = ?1 AND run_events.seq > ?2 AND run_events.device_id IS NULL) LIMIT 1",
            &[bound(run_id), bind(after)],
        )?
        .is_some())
    })
}

/// `copyRecordMemories(db, entries)`: each entry not waiting on anything, written; one that cannot
/// be is said and skipped.
fn copy_record_memories(answers: &RecordAnswers<'_>, entries: &Value) -> Outcome<Value> {
    for entry in entries.as_array().cloned().unwrap_or_default() {
        let copied = replica::memory_waiting_for(answers.db, &entry).and_then(|waiting| {
            if !waiting.is_null() {
                return Ok(());
            }
            answers
                .call("writeArrivedMemory", vec![entry.clone()])
                .map(|_| ())
        });
        if let Err(Thrown(problem)) = copied {
            eprintln!(
                "[eo] memory entry {} could not be copied from the record yet: {problem}",
                js_text(&entry["id"])
            );
        }
    }
    Ok(eo_js::undefined_value())
}

impl Unported for RecordAnswers<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if let Some(answered) = self.own(function, &args) {
            return answered;
        }
        if let Some(answered) = crate::core::repo::answer(self.db, function, &args) {
            return answered;
        }
        let whose = UNANSWERED
            .iter()
            .find(|(name, _)| *name == function)
            .map_or("no slice yet", |(_, whose)| whose);
        Err(Thrown(format!(
            "{function} is not ported yet ({whose}), so the record's answer could not be written here"
        )))
    }
}
