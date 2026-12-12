//! `record/deviceRecord.ts`: the record this desktop is talking to, whichever one that is
//! (EO-324, EO-325, ARCHITECTURE.md "The record"), as the core's supervisor reaches it
//! (`supervisor::seams::DeviceRecord`).
//!
//! The choice is made per call and not once at startup: a person signs in and out without
//! relaunching EO, and a record chosen at construction would leave a signed-in desktop scheduling
//! locally — invariant 1 broken. So `linked()` is asked each time, and the answer is whether this
//! machine has a record elsewhere to ask (its sign-in, read from the database and the keychain as
//! the backend left it: [`super::session`]). And per item: a project somebody moved is the
//! record's for ever (`theRecordOwns`), and one the person kept stays under this process's own
//! record, scheduled here beside the organisation's work.
//!
//! The supervisor's writes (the move, the run's events, the comment) are the local record's on
//! both sides — a record elsewhere is told by the queue, not by the writer — so what is routed
//! here is the asking: the offer, the claims, the sync. Installing the device record also starts
//! the queue's listeners ([`super::outbound`]) and marks these tables as a copy of the record
//! where they are one ([`super::record_role`]).

use std::rc::Rc;

use serde_json::{Value, json};

use super::answers::RecordAnswers;
use super::drain::{AttachmentStore, DrainOptions, drain_to_record};
use super::local_record::LocalRecord;
use super::outbound::{Outbound, queue_outbound};
use super::policy::{PolicySync, sync_policy};
use super::record_role::{RecordRole, items_on_moved_projects, locally_scheduled_item_ids};
use super::remote_record::{
    LocalFuture, RecordTransport, RemoteRecord, RemoteRecordOptions, TransportOf,
};
use super::session::{SessionStatus, SessionStore, client};
use super::sync_status::forget_sync_state;
use crate::core::bus::{Bus, Subscription};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::run_attachments::RunFileStore;
use crate::core::supervisor::seams::{
    self, LocalClaims, LocalOffer, LocalRelease, OfferInput, RecordFuture,
};
use crate::core::unported::Deps;

/// `SyncReason` (`policy/sync.ts`'s `PolicySyncReason`): a poll, or the record saying something
/// changed.
pub const POLLING: &str = "polling";
pub const PUBLISHED: &str = "published";

/// The machine's attachment store (`AttachmentStorage` on `<userData>/attachments`), as the drain
/// reads and writes it.
struct Files {
    db: Rc<Store>,
    store: RunFileStore,
}

impl AttachmentStore for Files {
    fn store_imported<'a>(
        &'a self,
        name: &'a Value,
        mime_type: &'a Value,
        data: Vec<u8>,
    ) -> LocalFuture<'a, Outcome<Value>> {
        Box::pin(async move {
            self.store
                .store_imported(
                    &self.db,
                    &super::remote_record::js_text(name),
                    mime_type.as_str(),
                    &data,
                )
                .map_err(Thrown)
        })
    }

    fn read<'a>(&'a self, path: &'a Value) -> LocalFuture<'a, Outcome<Option<Vec<u8>>>> {
        Box::pin(async move { Ok(path.as_str().and_then(|path| std::fs::read(path).ok())) })
    }

    fn remove_managed<'a>(&'a self, attachment: &'a Value) -> Option<LocalFuture<'a, Outcome<()>>> {
        Some(Box::pin(async move {
            if attachment["managed"] == json!(true)
                && let Some(path) = attachment["path"].as_str()
            {
                let _ = std::fs::remove_file(path);
            }
            Ok(())
        }))
    }
}

/// The device record's state, shared with the futures it hands out.
struct Inner {
    db: Rc<Store>,
    session: Rc<SessionStore>,
    local: Rc<LocalRecord>,
    /// `isTheRecord`: never on a desktop, whose core this is.
    is_the_record: bool,
    files: Files,
    policy: PolicySync,
    /// The last drain handed out; the next waits for it (EO-456).
    draining: tokio::sync::Mutex<()>,
    subscriptions: std::cell::RefCell<Vec<Subscription>>,
}

/// `createDeviceRecord(options)`.
#[derive(Clone)]
pub struct CoreDeviceRecord(Rc<Inner>);

thread_local! {
    /// The device record this thread's core installed, for the channels that reach it.
    static INSTALLED: std::cell::RefCell<Option<CoreDeviceRecord>> = const { std::cell::RefCell::new(None) };
}

/// The device record installed on this actor's thread, if any.
pub fn installed() -> Option<CoreDeviceRecord> {
    INSTALLED.with(|installed| installed.borrow().clone())
}

/// The device record of the core's supervisor, listening on its bus: its store marks a record
/// copy as one, its sign-in is read from `user_data` with the keychain's key.
pub fn install(
    core: &Rc<crate::core::Core>,
    writer: &std::sync::Arc<crate::ported::write::Writer>,
    user_data: &std::path::Path,
    keychain: &crate::link::Keychain,
) -> CoreDeviceRecord {
    let session = SessionStore::at(
        user_data,
        Rc::new(crate::core::providers::secrets::KeychainStore::new(
            keychain,
        )),
    );
    let record = CoreDeviceRecord::new(
        |replicas| crate::core::supervisor::install::store_on(core, writer).with_replicas(replicas),
        session,
        user_data,
    );
    record.listen(&core.bus);
    INSTALLED.with(|installed| *installed.borrow_mut() = Some(record.clone()));
    record
}

/// `markReplica`'s predicate over a device record not yet (or no longer) made.
fn replicas_of(weak: std::rc::Weak<Inner>) -> crate::core::store::Replicas {
    Rc::new(move |item_id: Option<&str>| {
        let Some(inner) = weak.upgrade() else {
            return false;
        };
        let record = CoreDeviceRecord(inner);
        record
            .role()
            .is_replica(&record.0.db, item_id)
            .unwrap_or(false)
    })
}

impl CoreDeviceRecord {
    /// The device record over the store `store` makes (handed the replica marker it is to ask),
    /// its sign-in read from `session`, its files under `user_data/attachments`.
    pub fn new(
        store: impl FnOnce(crate::core::store::Replicas) -> Store,
        session: SessionStore,
        user_data: &std::path::Path,
    ) -> Self {
        Self(Rc::new_cyclic(|weak| {
            let db = Rc::new(store(replicas_of(weak.clone())));
            let files = Files {
                db: Rc::clone(&db),
                store: RunFileStore {
                    root: user_data.join("attachments"),
                },
            };
            Inner {
                db,
                session: Rc::new(session),
                local: Rc::new(LocalRecord::default()),
                is_the_record: false,
                files,
                policy: PolicySync::default(),
                draining: tokio::sync::Mutex::new(()),
                subscriptions: std::cell::RefCell::new(Vec::new()),
            }
        }))
    }

    /// `queueOutbound(...)` on the core's bus. (`markReplica` is the store's, [`Self::replicas`].)
    pub fn listen(&self, bus: &Bus) {
        let weak = Rc::downgrade(&self.0);
        let linked: Rc<dyn Fn(&str) -> bool> = Rc::new(move |item_id: &str| {
            weak.upgrade()
                .is_some_and(|inner| CoreDeviceRecord(inner).the_record_owns(item_id))
        });
        let db = Rc::clone(&self.0.db);
        let on_queued: Rc<dyn Fn()> = Rc::new(move || sync_changed(&db));
        let subscriptions = queue_outbound(
            bus,
            Outbound {
                db: Rc::clone(&self.0.db),
                linked,
                on_queued: Some(on_queued),
            },
        );
        self.0.subscriptions.borrow_mut().extend(subscriptions);
    }

    /// `stop()`: stops listening for what this device does.
    pub fn stop(&self) {
        for subscription in self.0.subscriptions.borrow_mut().drain(..) {
            subscription.cancel();
        }
    }

    /// The transport to the record, or none for a desktop that is not signed in.
    fn transport(&self) -> Option<Rc<dyn RecordTransport>> {
        match client(&self.0.db, &self.0.session) {
            Ok(transport) => transport,
            Err(error) => {
                eprintln!("[eo] this machine's sign-in could not be read: {error}");
                None
            }
        }
    }

    /// This machine's sign-in, as the record reads it per call (the session channels write it,
    /// W8 C1).
    pub fn session(&self) -> Rc<SessionStore> {
        Rc::clone(&self.0.session)
    }

    /// `client.request(channel, payload)` for a caller beside the record (rust/W8.md LB-1, a
    /// project's move): the contract's envelope, or what the transport threw; none for a
    /// desktop that is not signed in.
    pub fn request(
        &self,
        channel: &str,
        payload: Value,
    ) -> Option<LocalFuture<'static, Result<Value, String>>> {
        let transport = self.transport()?;
        let channel = channel.to_owned();
        Some(Box::pin(async move {
            transport.request(&channel, payload).await
        }))
    }

    /// `linked()`: whether this machine has a record somewhere else.
    pub fn linked(&self) -> bool {
        self.transport().is_some()
    }

    /// `deviceId()`.
    pub fn device_id(&self) -> String {
        self.0
            .session
            .device_identity(&self.0.db)
            .unwrap_or_else(|_| super::session::LOCAL_DEVICE_ID.to_owned())
    }

    fn role(&self) -> RecordRole {
        let me = Rc::downgrade(&self.0);
        RecordRole {
            is_the_record: self.0.is_the_record,
            linked: Rc::new(move || {
                me.upgrade()
                    .is_some_and(|inner| CoreDeviceRecord(inner).linked())
            }),
        }
    }

    /// `isProjectReplica(db, projectId)`, as `markReplica` is handed it: the desktop as a whole
    /// for no project, a project somebody moved for one (the door's ask, W8 M1a).
    pub fn is_project_replica(&self, project_id: Option<&str>) -> bool {
        self.role()
            .is_project_replica(&self.0.db, project_id)
            .unwrap_or(false)
    }

    /// `theRecordOwns(itemId)`: a project somebody moved, unconditionally; an item on none while
    /// this machine has a record; never on the record itself.
    pub fn the_record_owns(&self, item_id: &str) -> bool {
        self.role().owns(&self.0.db, item_id).unwrap_or(false)
    }

    /// `sideCallCosts`' listener (`record/outbound.ts`, EO-514), for the core's own writer of a
    /// side call's row (rust/W8.md LE-2): what a side call about an item the record owns cost,
    /// queued for the record. `call` is the row as `recordSideCall` holds it.
    pub fn queue_side_call(&self, call: &Value) -> Outcome<()> {
        let Some(item_id) = call.get("itemId").and_then(Value::as_str) else {
            return Ok(());
        };
        if !self.the_record_owns(item_id) {
            return Ok(());
        }
        let db = &self.0.db;
        let command = super::outbound::side_call_command(&db.new_id(), call, item_id);
        super::queue::enqueue_command(db, &command, item_id, db.now())?;
        sync_changed(db);
        Ok(())
    }

    /// `markReplica(db, isReplica, isProjectReplica)`: what the store asks before it pushes to a
    /// tracker.
    pub fn replicas(&self) -> crate::core::store::Replicas {
        replicas_of(Rc::downgrade(&self.0))
    }

    /// The remote record, on this call's sign-in.
    fn remote(&self) -> RemoteRecord {
        let db = Rc::clone(&self.0.db);
        let session = Rc::clone(&self.0.session);
        let transport: TransportOf = Rc::new(move || client(&db, &session).ok().flatten());
        let db = Rc::clone(&self.0.db);
        RemoteRecord::new(RemoteRecordOptions {
            local: Rc::clone(&self.0.local),
            transport,
            device_id: self.device_id(),
            on_sync_change: Some(Rc::new(move || sync_changed(&db))),
        })
    }

    fn answers(&self) -> RecordAnswers<'_> {
        RecordAnswers {
            db: &self.0.db,
            role: self.role(),
        }
    }

    /// The one piece of tidying the switch owes: a line about being out of touch with a record
    /// this machine no longer has.
    fn forget_if_unlinked(&self, linked: bool) -> Outcome<()> {
        if !linked {
            forget_sync_state(&self.0.db)?;
        }
        Ok(())
    }

    /// The claims this device holds, split by whose record is meant to be holding them.
    fn split(&self, item_ids: &[String]) -> (Vec<Value>, Vec<String>) {
        let mut managed = Vec::new();
        let mut kept = Vec::new();
        for item_id in item_ids {
            if self.the_record_owns(item_id) {
                managed.push(json!(item_id));
            } else {
                kept.push(item_id.clone());
            }
        }
        (managed, kept)
    }

    /// `remote.memoryConsolidations(scope)` (EO-482): a moved project's consolidations, which its
    /// organisation's record keeps, every page of them; this replica's where the record cannot be
    /// asked (`memory:consolidations` under `core`, F1b).
    pub async fn memory_consolidations(&self, scope: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .memory_consolidations(Deps::new(&self.0.db, &answers), scope)
            .await
    }

    /// `remote.writeMemory(request)` (EO-482): a person's memory write on a moved project, made
    /// by its organisation's record (`memory:add/edit/retire/restore` under `core`, W8 C2).
    pub async fn write_memory(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .write_memory(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.restoreMemoryConsolidation(consolidationId)` (EO-482, W8 C2).
    pub async fn restore_memory_consolidation(&self, consolidation_id: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .restore_memory_consolidation(Deps::new(&self.0.db, &answers), consolidation_id)
            .await
    }

    /// `remote.changeDependencies(request)` (EO-600): a reorder card's change to an item the
    /// organisation's record holds, judged and written there (`assist:approve`, rust/W8.md LA-3).
    pub async fn change_dependencies(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .change_dependencies(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `updateItemType(request)` (EO-735) as the device record routes it: the organisation's record
    /// for a type on a project moved to it, where "cannot be reached" is a refusal rather than a
    /// local write; `None` for a type this database answers (`itemTypes:update`, W8 LB-1).
    pub async fn update_item_type(&self, request: &Value) -> Option<Outcome<Value>> {
        let type_id = request
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let on_the_record = !self.0.is_the_record
            && self
                .0
                .db
                .read(|connection| {
                    let project = crate::core::store::sql::first(
                        connection,
                        "SELECT project_id FROM item_types WHERE item_types.id = ?1",
                        &[crate::core::store::sql::bound(type_id)],
                    )?;
                    match project.and_then(|row| row.into_iter().next()) {
                        Some(rusqlite::types::Value::Text(project_id)) => {
                            super::record_role::project_moved_to_the_record(connection, &project_id)
                        }
                        _ => Ok(false),
                    }
                })
                .unwrap_or(false);
        if !on_the_record {
            return None;
        }
        let remote = self.remote();
        let answers = self.answers();
        Some(
            remote
                .update_item_type(Deps::new(&self.0.db, &answers), request)
                .await,
        )
    }

    /// `remote.createItemFromModule(request)` (EO-433): a module's creation from a run on an item
    /// the organisation's record holds, made there (`modules.create` under `core`, W8 LA-1).
    pub async fn create_item_from_module(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .create_item_from_module(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.restoreSkillVersion(request)` (EO-728, W8 C2).
    pub async fn restore_skill_version(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .restore_skill_version(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.handleMessage(request)` (EO-726, W8 LF-1): a press on a message copied from the
    /// organisation's record (`isRecordCopy`), sent to the record, the copy written back or
    /// forgotten as the record answers.
    pub async fn handle_message(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .handle_message(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.updateConflict(request)` (EO-534, W8 LA-2): a held template update on a pipeline
    /// the organisation's record holds, read there.
    pub async fn update_conflict(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .update_conflict(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.templateStatus(request)` (EO-536, W8 LA-2).
    pub async fn template_status(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .template_status(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.resolveUpdateConflict(request)` (EO-534, W8 LA-2): resolved on the record.
    pub async fn resolve_update_conflict(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .resolve_update_conflict(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `remote.updateConflictChat(request)` (EO-533, W8 LB-3): the chat about an update conflict
    /// the organisation's record holds, opened there and kept here.
    pub async fn update_conflict_chat(&self, request: &Value) -> Outcome<Value> {
        let remote = self.remote();
        let answers = self.answers();
        remote
            .update_conflict_chat(Deps::new(&self.0.db, &answers), request)
            .await
    }

    /// `options.isTheRecord`: whether this database is an organisation's record itself.
    pub fn is_the_record(&self) -> bool {
        self.0.is_the_record
    }

    /// `sync(reason)` / `flush()`: one drain at a time (EO-456).
    pub async fn sync(&self, reason: &str, queue_only: bool) -> Outcome<Value> {
        let _turn = self.0.draining.lock().await;
        if !self.linked() {
            return Ok(super::drain::DrainResult::default().to_json());
        }
        let remote = self.remote();
        let answers = self.answers();
        let deps = Deps::new(&self.0.db, &answers);
        let db = Rc::clone(&self.0.db);
        let on_change = move || sync_changed(&db);
        let db = Rc::clone(&self.0.db);
        let on_run_events =
            move |run_id: &str| db.push("runs:progress", json!({ "runId": run_id }));
        let device_id = self.device_id();
        let drained = drain_to_record(
            deps,
            &DrainOptions {
                record: &remote,
                local: &self.0.local,
                device_id: &device_id,
                batch_size: None,
                pull_page_size: None,
                attachments: (!queue_only).then_some(&self.0.files as &dyn AttachmentStore),
                on_change: (!queue_only).then_some(&on_change as &dyn Fn()),
                on_run_events: (!queue_only).then_some(&on_run_events as &dyn Fn(&str)),
                queue_only,
            },
        )
        .await?;
        if queue_only {
            return Ok(drained.to_json());
        }
        // After the drain and never instead of it, inside a boundary of its own: a policy that
        // could not be applied must not stop this device shipping what it did.
        if self.0.policy.due(reason, self.0.db.now()) {
            let address = match self.0.session.status(&self.0.db) {
                Ok(SessionStatus::SignedIn { address, .. }) => Some(address),
                _ => None,
            };
            match sync_policy(&self.0.db, self.transport(), &self.0.session, address).await {
                Ok(Some(true)) => sync_changed(&self.0.db),
                Ok(_) => {}
                Err(error) => {
                    eprintln!("[eo] the organisation's policy could not be applied: {error}");
                }
            }
        }
        Ok(drained.to_json())
    }
}

/// `onSyncChange`: the board and the sync line are both things an open screen is showing.
fn sync_changed(db: &Store) {
    db.push("items:changed", json!({}));
    db.push("config:changed", json!({}));
}

/// The tick input with only the items `keep` says.
fn items_where(tick_input: &Value, keep: impl Fn(&str) -> bool) -> Value {
    let mut input = tick_input.clone();
    if let Some(items) = input.get_mut("items").and_then(Value::as_array_mut) {
        items.retain(|item| keep(item["id"].as_str().unwrap_or_default()));
    }
    input
}

fn leases(found: &Value) -> Vec<Value> {
    found.as_array().cloned().unwrap_or_default()
}

impl seams::DeviceRecord for CoreDeviceRecord {
    fn sync(&self) -> Option<seams::LocalFuture<Outcome<()>>> {
        let record = self.clone();
        Some(Box::pin(async move {
            record.sync(POLLING, false).await.map(|_| ())
        }))
    }

    /// `flush()`: one drain at a time, of the queue alone (EO-456).
    fn flush(&self) -> Option<seams::LocalFuture<Outcome<()>>> {
        let record = self.clone();
        Some(Box::pin(async move {
            record.sync(POLLING, true).await.map(|_| ())
        }))
    }

    /// `watchReports`: where a watch on a step that keeps checking now stands, queued for the
    /// record that holds its item (`asRecordWatch`, EO-456).
    fn watch_written(&self, watch: &Value) {
        let item_id = watch["itemId"].as_str().unwrap_or_default().to_owned();
        if !self.the_record_owns(&item_id) {
            return;
        }
        let mut command = json!({ "kind": "watch", "id": uuid::Uuid::now_v7().to_string() });
        for field in [
            "itemId",
            "stepId",
            "initiationId",
            "startedAt",
            "lastCheckedAt",
            "nextCheckAt",
            "checks",
            "consecutiveFailures",
            "lastError",
            "postedNewsIds",
        ] {
            command[field] = watch.get(field).cloned().unwrap_or(Value::Null);
        }
        command["updatedAt"] = json!(0);
        let db = &self.0.db;
        match super::queue::enqueue_watch_command(db, &command, &item_id, db.now()) {
            Ok(()) => sync_changed(db),
            Err(error) => eprintln!(
                "[eo] a watch could not be queued for the record: {}",
                error.0
            ),
        }
    }

    fn device_id(&self) -> Option<String> {
        Some(CoreDeviceRecord::device_id(self))
    }

    /// `sendMessage(input)` (EO-726): about no project, this database's; on the record itself, to
    /// each admin at once; about a project somebody moved, the record's — refused rather than
    /// written here when it cannot be reached, a desktop that has signed out included; anything
    /// else this database's.
    fn send_message(&self, input: &Value) -> Option<seams::LocalFuture<Outcome<Value>>> {
        let project_id = input["projectId"].as_str()?.to_owned();
        if self.role().is_the_record {
            let db = Rc::clone(&self.0.db);
            let input = input.clone();
            return Some(Box::pin(async move {
                let sent =
                    crate::core::store::messages::send_message_to_admins(&db, &input, None, None)?;
                Ok(json!({ "ok": true, "messages": sent }))
            }));
        }
        let moved = self
            .0
            .db
            .read(|connection| {
                super::record_role::project_moved_to_the_record(connection, &project_id)
            })
            .ok()?;
        if !moved {
            return None;
        }
        let record = self.clone();
        let input = input.clone();
        Some(Box::pin(async move {
            let remote = record.remote();
            let answers = record.answers();
            remote
                .send_message(Deps::new(&record.0.db, &answers), &input)
                .await
        }))
    }

    /// What this machine may run: what the record leased it, then what it still schedules for
    /// itself, in that order, since capacity is finite.
    fn offer_work<'a>(
        &'a self,
        input: OfferInput,
        local: LocalOffer<'a>,
    ) -> RecordFuture<'a, Outcome<Vec<(Value, Value)>>> {
        Box::pin(async move {
            if !self.linked() {
                forget_sync_state(&self.0.db)?;
                // Everything except what was handed over: a moved project is the record's to
                // schedule, and signing out is a long outage, not a way back.
                let moved = self.0.db.read(items_on_moved_projects)?;
                let mine = if moved.is_empty() {
                    input.tick_input
                } else {
                    items_where(&input.tick_input, |id| !moved.iter().any(|one| one == id))
                };
                return local(input.capacity, mine);
            }
            let remote = self.remote();
            let answers = self.answers();
            let asked = json!({
                "deviceId": input.device_id,
                "capacity": input.capacity,
                "blockedRuntimes": input.blocked_runtimes,
            });
            let from_the_record: Vec<(Value, Value)> = remote
                .offer_work(Deps::new(&self.0.db, &answers), &asked)
                .await?
                .into_iter()
                .map(|offer| (offer["dispatch"].clone(), offer["lease"].clone()))
                .collect();
            // Nought is still asked for: work no cap holds back is offered past it (EO-616).
            let Some(capacity) = input.capacity else {
                return Ok(from_the_record);
            };
            let spare = (capacity - from_the_record.len() as i64).max(0);
            // Only the items on projects this machine kept; the rest of the tick input (the
            // caps, the active runs) is the machine's and stays whole.
            let mine = self.0.db.read(locally_scheduled_item_ids)?;
            if mine.is_empty() {
                return Ok(from_the_record);
            }
            let locally = local(
                Some(spare),
                items_where(&input.tick_input, |id| mine.iter().any(|one| one == id)),
            )?;
            Ok(from_the_record.into_iter().chain(locally).collect())
        })
    }

    fn renew_claims<'a>(
        &'a self,
        device_id: &'a str,
        item_ids: &'a [String],
        local: LocalClaims<'a>,
    ) -> RecordFuture<'a, Outcome<Value>> {
        Box::pin(async move {
            let linked = self.linked();
            if !linked {
                self.forget_if_unlinked(linked)?;
                return local(device_id, item_ids);
            }
            let (managed, kept) = self.split(item_ids);
            // Both asked at once: the local record's writes are made while the request is out.
            let here = local(device_id, &kept)?;
            let remote = self.remote();
            let answers = self.answers();
            let there = remote
                .renew_claims(Deps::new(&self.0.db, &answers), &json!(device_id), &managed)
                .await?;
            Ok(Value::Array(
                there.into_iter().chain(leases(&here)).collect(),
            ))
        })
    }

    fn release_lease<'a>(
        &'a self,
        lease: &'a Value,
        local: LocalRelease<'a>,
    ) -> RecordFuture<'a, Outcome<()>> {
        Box::pin(async move {
            let linked = self.linked();
            self.forget_if_unlinked(linked)?;
            let item_id = lease["itemId"].as_str().unwrap_or_default();
            if !self.the_record_owns(item_id) {
                return local(lease);
            }
            let remote = self.remote();
            let answers = self.answers();
            remote
                .release_lease(Deps::new(&self.0.db, &answers), lease)
                .await
        })
    }

    fn release_leases_of<'a>(
        &'a self,
        device_id: &'a str,
        still_held: &'a [String],
        local: LocalClaims<'a>,
    ) -> RecordFuture<'a, Outcome<Value>> {
        Box::pin(async move {
            let linked = self.linked();
            if !linked {
                self.forget_if_unlinked(linked)?;
                return local(device_id, still_held);
            }
            let (managed, kept) = self.split(still_held);
            let here = local(device_id, &kept)?;
            let remote = self.remote();
            let answers = self.answers();
            let there = remote
                .release_leases_of(
                    Deps::new(&self.0.db, &answers),
                    &json!(device_id),
                    Some(managed.as_slice()),
                )
                .await?;
            Ok(Value::Array(
                there.into_iter().chain(leases(&here)).collect(),
            ))
        })
    }
}
