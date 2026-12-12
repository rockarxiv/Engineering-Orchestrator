//! The tick (`runSupervisor.ts:10854-11448`): `tickInputNow`, `capacityFor`, `offerWork`,
//! `runTickOnce` and the holds it notes, on S1's `buildTickInput` and W7b's `tick`, with
//! `reconcile`'s barrier in front of it.
//!
//! **The barrier.** Every trigger — the interval, the debounce, `runOnce`, a resume — reaches
//! [`Supervisor::tick_now`], and it waits there while `reconciling` stands, so nothing is
//! dispatched before reconcile has finished with what the last process left running.
//!
//! **One pass at a time.** A trigger that arrives while a pass is in flight asks for another and
//! joins the one in flight; the rerun starts once it ends.
//!
//! **The device asks, the record decides** (EO-324): the input, the capacity this device has
//! left ([`super::slots::Slots::capacity_for`]) and the blocked runtimes go to the record, whose
//! answer is work it has already leased to this device.
//!
//! The pack's two scheduling callbacks (`capacityKeyOf` for a pack's workspace kind, and
//! `dispatchGate`) are asked of the pack once per pass, before the input is built, and answered
//! from that table while the scheduler runs synchronously ([`SchedulingAnswers`]).

use std::cell::RefCell;

use serde_json::{Value, json};

use super::asked::JsSet;
use super::build_tick_input::{
    Eligibility, PackScheduling, Tick, build_eligibility_input, build_tick_input, tick_input,
};
use super::builtins::WorkspaceKind;
use super::run_supervisor::{
    FORCED_RESTARTS_KEY, REVIEW_ACTION, SYSTEM_ROLE, Supervisor, opt_text, text,
};
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::unported::Deps;

/// `NONE_KIND` and the other kinds the core ships (EO-296, EO-299).
pub const NONE_KIND: &str = "none";
pub const FOLDER_KIND: &str = "folder";
pub const SCRATCH_KIND: &str = "scratch";

/// What the pack answered for this pass: each item's capacity key at its step where its kind is
/// the pack's, and the pack's gate on it there.
#[derive(Default)]
pub struct SchedulingAnswers {
    /// `(itemId, stepId) → key`.
    keys: Vec<(String, String, Value)>,
    /// `(itemId, stepId) → refusal | null`.
    gates: Vec<(String, String, Value)>,
    /// Whether the pack has a gate at all.
    gated: bool,
}

impl SchedulingAnswers {
    fn of(answer: &Value) -> Self {
        let rows = |key: &str| -> Vec<(String, String, Value)> {
            answer
                .get(key)
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .map(|row| {
                            (
                                text(row, "itemId").to_owned(),
                                text(row, "stepId").to_owned(),
                                row.get("answer").cloned().unwrap_or(Value::Null),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            keys: rows("capacityKeys"),
            gates: rows("gates"),
            gated: answer
                .get("gated")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    /// The pack's capacity key for `item` at its step, where the pack was asked it this pass
    /// (`scheduling.capacityKeyOf`, as `dispatchPlace` asks it).
    pub(crate) fn capacity_key(&self, item: &Value) -> Option<Value> {
        Self::find(&self.keys, item, "capacityKeyOf").ok()
    }

    fn find(rows: &[(String, String, Value)], item: &Value, what: &str) -> Outcome<Value> {
        let (item_id, step_id) = (text(item, "id"), text(item, "stepId"));
        rows.iter()
            .find(|(item, step, _)| item == item_id && step == step_id)
            .map(|(_, _, answer)| answer.clone())
            .ok_or_else(|| {
                Thrown(format!(
                    "the pack was not asked its {what} for {item_id} at {step_id} this tick (rust/W7D.md: the pack's scheduling over call pack.*)"
                ))
            })
    }
}

impl Supervisor {
    // ── Workspace kinds ──

    /// `kindFor(item)`'s slug: none for a preview, else the workspace the item resolves to.
    pub(crate) fn kind_slug(&self, item: &Value) -> Outcome<String> {
        if item.get("previewAt").is_some_and(|at| !at.is_null()) {
            return Ok(NONE_KIND.into());
        }
        let (answers, store) = self.deps();
        let resolved =
            super::workspace_resolution::resolve_item_workspace(Deps::new(store, &answers), item)?;
        Ok(text(&resolved, "kind").to_owned())
    }

    /// The core's own kind for a slug (`coreKinds`), or `None` for a pack's (asked over
    /// `call pack.*`). A pack's own kind of one of these slugs is not supported yet: the core's
    /// answers.
    pub(crate) fn core_kind(&self, slug: &str) -> Option<Box<dyn WorkspaceKind>> {
        match slug {
            NONE_KIND => Some(Box::new(super::none_kind::NoneKind::new(
                self.options.no_disk_root.clone(),
            ))),
            FOLDER_KIND => Some(Box::new(super::folder_kind::FolderKind)),
            SCRATCH_KIND => Some(Box::new(super::scratch_kind::ScratchKind::new(
                super::scratch_kind::default_scratch_root(),
            ))),
            _ => None,
        }
    }

    /// The pack's answers for this pass (`capacityKeyOf` on its kinds, `dispatchGate`).
    pub(crate) async fn scheduling_answers(&self) -> Outcome<std::rc::Rc<SchedulingAnswers>> {
        let answer = self.pack("scheduling", "answers", json!({})).await?;
        let answers = std::rc::Rc::new(SchedulingAnswers::of(&answer));
        *self.last_scheduling.borrow_mut() = Some(std::rc::Rc::clone(&answers));
        Ok(answers)
    }

    /// `dispatchBlockerFor(itemId)` asked synchronously (a channel's handler): on the pack's
    /// answers of the last tick.
    pub fn dispatch_blocker_now(&self, item_id: &str) -> Outcome<Value> {
        let answers = self.last_scheduling.borrow().clone().unwrap_or_default();
        self.with_scheduling(&answers, |scheduling| {
            let (unported, store) = self.deps();
            super::build_tick_input::dispatch_blocker_of(
                Deps::new(store, &unported),
                scheduling,
                &self.eligibility()?,
                item_id,
            )
        })
    }

    /// `eligibilityNow()`'s givens.
    pub(crate) fn eligibility(&self) -> Outcome<Eligibility> {
        let guards = self.read_guards()?;
        let (paused, closing) = {
            let state = self.state.borrow();
            (state.paused, state.closing)
        };
        let mut eligibility = Eligibility::new(paused, self.now() as f64);
        eligibility.attempt_limit = guards
            .get("perItemAttemptLimit")
            .and_then(Value::as_f64)
            .unwrap_or(f64::INFINITY);
        eligibility.watch_hold = self.seams.builtins.watch_hold();
        if !closing {
            eligibility.pause_exempt_roles.add(json!(SYSTEM_ROLE));
        }
        Ok(eligibility)
    }

    /// `tickInputNow()`'s givens: the caps (the guards', read each tick), trials first, and the
    /// one role no cap holds (EO-616).
    pub(crate) fn tick_givens(&self) -> Outcome<Tick> {
        let guards = self.read_guards()?;
        let mut uncapped_roles = JsSet::new();
        uncapped_roles.add(json!(SYSTEM_ROLE));
        Ok(Tick {
            eligibility: self.eligibility()?,
            limits: self.limits()?,
            trials_first: guards
                .get("trialsFirst")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            uncapped_roles,
        })
    }

    /// Runs `work` with the pack's scheduling callbacks answered from `answers`.
    pub(crate) fn with_scheduling<T>(
        &self,
        answers: &SchedulingAnswers,
        work: impl FnOnce(PackScheduling<'_>) -> Outcome<T>,
    ) -> Outcome<T> {
        let capacity_key_of = |item: &Value| -> Outcome<Value> {
            let slug = self.kind_slug(item)?;
            match self.core_kind(&slug) {
                Some(kind) => {
                    let (unported, store) = self.deps();
                    kind.capacity_key_of(Deps::new(store, &unported), item)
                }
                None => SchedulingAnswers::find(&answers.keys, item, "capacity key"),
            }
        };
        let dispatch_gate = |item: &Value, step: &Value| -> Outcome<Value> {
            let mut at = item.clone();
            if let Some(fields) = at.as_object_mut() {
                fields.insert(
                    "stepId".into(),
                    step.get("id").cloned().unwrap_or(Value::Null),
                );
            }
            SchedulingAnswers::find(&answers.gates, &at, "gate")
        };
        let scheduling = PackScheduling {
            capacity_key_of: Some(&capacity_key_of),
            dispatch_gate: answers
                .gated
                .then_some(&dispatch_gate as &dyn Fn(&Value, &Value) -> Outcome<Value>),
        };
        work(scheduling)
    }

    /// `tickInputNow()` plus the tick's `reservedSlots`, as JSON.
    fn tick_input_now(&self, scheduling: PackScheduling<'_>) -> Outcome<Value> {
        let (answers, store) = self.deps();
        let mut raw =
            build_tick_input(Deps::new(store, &answers), scheduling, &self.tick_givens()?)?;
        let reserved = self.slots.reserved_slots(&self.store)?;
        if let Some(fields) = raw.as_object_mut() {
            fields.insert("reservedSlots".into(), json!(reserved));
        }
        Ok(raw)
    }

    /// `dispatchBlockerFor(itemId)`: the project's reason, then the scheduler's, named (KAN-161).
    pub async fn dispatch_blocker_for(&self, item_id: &str) -> Outcome<Value> {
        let answers = self.scheduling_answers().await?;
        self.with_scheduling(&answers, |scheduling| {
            let (unported, store) = self.deps();
            super::build_tick_input::dispatch_blocker_of(
                Deps::new(store, &unported),
                scheduling,
                &self.eligibility()?,
                item_id,
            )
        })
    }

    // ── runTickOnce ──

    /// `void runTickOnce()`.
    pub fn run_tick_once(&self) {
        let me = self.this();
        tokio::task::spawn_local(async move { me.tick_now().await });
    }

    /// `runTickOnce()`: through the barrier, one pass at a time.
    pub(crate) async fn tick_now(&self) {
        // The barrier: no dispatch before reconcile.
        loop {
            let notified = self.settled.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.state.borrow().reconciling {
                break;
            }
            notified.await;
        }
        let joining = {
            let mut state = self.state.borrow_mut();
            if state.tick_in_flight {
                state.rerun_requested = true;
                true
            } else {
                state.tick_in_flight = true;
                false
            }
        };
        if joining {
            loop {
                let notified = self.settled.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !self.state.borrow().tick_in_flight {
                    return;
                }
                notified.await;
            }
        }
        if let Err(error) = self.tick_pass().await {
            self.warn("the tick failed", &error);
        }
        let rerun = {
            let mut state = self.state.borrow_mut();
            state.tick_in_flight = false;
            std::mem::take(&mut state.rerun_requested)
        };
        self.settled.notify_waiters();
        if rerun {
            self.run_tick_once();
        }
    }

    /// One pass's body.
    async fn tick_pass(&self) -> Outcome<()> {
        // The core is busy for the pass, but not while a forced restart's turn waits on its
        // backend (below).
        let mut busy = Some(self.busy());
        self.seams.reviews.cancel_carried_on_chat_reviews();
        if self.options.dispatches {
            self.renew_claims().await?;
        }
        if let Some(sync) = self.seams.record.sync() {
            sync.await?;
        }
        self.announce_daily_budget_default()?;
        // Forced-close replacements first (S7's `restartableIntents`): the tick runs nothing
        // else while one may happen now.
        let intents = self.restartable_intents()?;
        if self.options.dispatches && !intents.is_empty() {
            // Awaited to their ends, as the TypeScript awaits them; a turn waiting on its backend
            // is not the core's work (`Busy`).
            drop(busy.take());
            self.seams
                .mentions
                .restart_forced_runs(Value::Array(intents))
                .await;
            busy = Some(self.busy());
            if !self.restartable_intents()?.is_empty() {
                return Ok(());
            }
        }
        let closing = self.state.borrow().closing;
        if self.options.dispatches && !closing {
            self.offer_replies_and_mentions()?;
        }
        let answers = self.scheduling_answers().await?;
        let (offered, capacity, raw) = self.with_scheduling(&answers, |scheduling| {
            let raw = self.tick_input_now(scheduling)?;
            self.settle_review_criteria_asks(&raw, scheduling)?;
            self.note_pull_request_holds(&raw, scheduling)?;
            self.note_unrunnable_steps(&raw, scheduling)?;
            self.note_touches_holds(&raw, scheduling)?;
            // A runtime blocked here (EO-796, EO-798): settled, its items told, and left out of
            // the pick (S9's).
            let offered = self.hold_blocked_runtimes(&raw, scheduling)?;
            let global = raw
                .get("limits")
                .and_then(|limits| limits.get("globalConcurrency"))
                .and_then(Value::as_i64)
                .unwrap_or(1);
            let capacity = self
                .slots
                .capacity_for(&self.store, global, self.options.dispatches)?;
            Ok((offered, capacity, raw))
        })?;
        // After the pick rather than inside it, as the pack's lines on a route limit are asked
        // over the link (F1b); nothing the pick read changes, the hold being derived.
        self.note_route_limit_holds(&raw).await?;
        drop(raw);
        // The device asks; the record decides (EO-324), whichever record that is (S12b).
        let offers = self.offer_work_now(&answers, offered, capacity).await?;
        for (dispatch, lease) in offers {
            let me = self.this();
            self.spawn(async move { me.execute_dispatch(dispatch, lease).await });
        }
        self.seams.reviews.review_quiet_chats();
        self.seams.reviews.write_unwritten_review_notes();
        drop(busy);
        Ok(())
    }

    /// `device.renewClaims()`: this device says its claims still stand (EO-322), to whichever
    /// record granted each (S12b).
    async fn renew_claims(&self) -> Outcome<()> {
        let held = self.renew_claims_now().await?;
        self.slots.standing(&held);
        Ok(())
    }

    /// `forcedRestartIntents()`.
    pub(crate) fn forced_restart_intents(&self) -> Outcome<Vec<Value>> {
        let stored = self.store.read(|connection| {
            crate::core::repo::settings::get_setting(connection, FORCED_RESTARTS_KEY, &json!([]))
        })?;
        Ok(stored.as_array().cloned().unwrap_or_default())
    }

    /// The scheduler's second door (R-02): a reply waiting to be read (`deferredReplyItemIds`), a
    /// reply to a parked builtin or module for the system agent to read, an open mention of an
    /// agent — each held while a pause holds its agent (EO-615) or its runtime is blocked here
    /// (EO-796), and a mention past the depth cap refused (EO-212). S7's to answer.
    fn offer_replies_and_mentions(&self) -> Outcome<()> {
        for item_id in self.deferred_reply_item_ids()? {
            let me = self.this();
            self.spawn(async move {
                me.seams
                    .mentions
                    .resume_item(item_id, Some("scheduler".into()))
                    .await;
            });
        }
        let shelved = JsSet::of(&self.ask("itemsOnArchivedProjects", Vec::new())?);
        let live = self.ask("listItemsIncludingArchived", Vec::new())?;
        let answerable: Vec<Value> = live
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|item| item.get("archivedAt").is_none_or(Value::is_null))
            .map(|item| item["id"].clone())
            .filter(|id| !shelved.has(id))
            .collect();
        let interpret = self.interpret_replies()?;
        let (interpretations, responses) = {
            let (answers, store) = self.deps();
            let deps = Deps::new(store, &answers);
            (
                super::manual_dispatch::find_pending_interpretations(deps, &answerable, interpret)?,
                super::manual_dispatch::find_pending_responses(deps, &answerable)?,
            )
        };
        for pending in interpretations {
            let agent = match opt_text(&pending, "agentId") {
                Some(agent_id) => self.get_agent(agent_id)?,
                None => None,
            };
            let item_id = text(&pending, "itemId");
            if self.held_back(agent.as_ref(), Some(item_id))?
                || self.waits_for_runtime_of(agent.as_ref(), item_id)?
            {
                continue;
            }
            let me = self.this();
            self.spawn(async move { me.seams.mentions.interpret(pending).await });
        }
        for pending in responses {
            let agent = match opt_text(&pending, "agentId") {
                Some(agent_id) => self.get_agent(agent_id)?,
                None => None,
            };
            let item_id = text(&pending, "itemId");
            if self.held_back(agent.as_ref(), Some(item_id))?
                || self.waits_for_runtime_of(agent.as_ref(), item_id)?
            {
                continue;
            }
            if let Some(too_deep) = self.mention_depth_blocker(&pending)? {
                self.refuse_mention_depth(&pending, &too_deep)?;
                continue;
            }
            let me = self.this();
            self.spawn(async move { me.seams.mentions.respond(pending).await });
        }
        Ok(())
    }

    /// `announceDailyBudgetDefault(db)` (EO-211): once, before the first dispatch of the upgrade,
    /// an installation given a daily ceiling it never chose is told so.
    fn announce_daily_budget_default(&self) -> Outcome<()> {
        const NOTICE_KEY: &str = "engine.guards.dailyBudgetDefaultAnnounced";
        let read = |key: &str| {
            self.store.read(|connection| {
                crate::core::repo::settings::get_setting(connection, key, &Value::Null)
            })
        };
        if read(NOTICE_KEY)? == json!(true) {
            return Ok(());
        }
        let saved = read("engine.guards")?;
        if saved
            .as_object()
            .is_some_and(|saved| saved.contains_key("dailyBudgetCents"))
        {
            return Ok(());
        }
        let cents = 5_000;
        let project = self.ask("activeProjectId", Vec::new())?;
        let candidates = |project: Option<&str>| -> Outcome<Option<String>> {
            self.store.read(|connection| {
                let mut sql = String::from(
                    "SELECT id FROM items WHERE archived_at IS NULL AND held_at IS NULL AND step_id IS NOT NULL \
                     AND step_id NOT IN ('assist', 'scenario')",
                );
                if project.is_some() {
                    sql.push_str(" AND project_id = ?1");
                }
                sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT 1");
                let mut statement = connection.prepare(&sql)?;
                let mut rows = match project {
                    Some(project) => statement.query([project])?,
                    None => statement.query([])?,
                };
                Ok(match rows.next()? {
                    Some(row) => Some(row.get::<_, String>(0)?),
                    None => None,
                })
            })
        };
        let item = match candidates(project.as_str())? {
            Some(item) => Some(item),
            None => candidates(None)?,
        };
        let Some(item_id) = item else {
            return Ok(());
        };
        let body = [
            format!(
                "This installation now has a daily spend ceiling of {cents}¢ (${:.2}), across every ticket.",
                f64::from(cents) / 100.0
            ),
            String::new(),
            "It had none before. Nothing saved here said what a day may cost, so EO has applied its own figure rather than leave the day unbounded: once the day's spend reaches it, the run that would pass it stops and asks you to authorise more.".into(),
            String::new(),
            "Settings → Guardrails is where to change it. Clearing \"Daily budget\" there puts you back where you were — no ceiling at all.".into(),
        ]
        .join("\n");
        self.post_comment(json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "kind": "note",
            "mentions": [{ "type": "human" }],
            "body": body,
        }))?;
        crate::core::repo::settings::set_setting(&self.store, NOTICE_KEY, &json!(true))
    }

    // ── The holds the tick notes ──

    /// `dispatchBlockers(input)`, as JSON `{ item, blocker }` pairs.
    fn blockers(&self, raw: &Value, scheduling: PackScheduling<'_>) -> Outcome<Vec<Value>> {
        let input = tick_input(raw, scheduling)?;
        let blocked =
            eo_engine::scheduler::dispatch_blockers(&input.eligibility).map_err(Thrown)?;
        let blocked = serde_json::to_value(blocked).map_err(|error| Thrown(error.to_string()))?;
        Ok(blocked.as_array().cloned().unwrap_or_default())
    }

    /// The start of the item's stay on its step (`stepEntryTimes`), or its creation.
    fn entered_at(&self, item: &Value) -> Outcome<f64> {
        let times = self.ask("stepEntryTimes", vec![json!([text(item, "id")])])?;
        let entered =
            crate::core::memory::js::map_get(Some(&times), &json!(text(item, "id"))).cloned();
        Ok(entered
            .and_then(|at| at.as_f64())
            .or_else(|| item.get("createdAt").and_then(Value::as_f64))
            .unwrap_or(0.0))
    }

    /// Whether EO has said `body` on the item since `since`.
    fn already_said(&self, item_id: &str, since: f64, body: &str) -> Outcome<bool> {
        Ok(comments::list_comments_for_item(&self.store, item_id)?
            .iter()
            .any(|comment| {
                comment
                    .get("createdAt")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    >= since
                    && text(comment, "authorType") == "engine"
                    && text(comment, "body") == body
            }))
    }

    /// Posts `body` once for each stay on the step, then announces the item.
    fn note_once(&self, item: &Value, body: String) -> Outcome<()> {
        let since = self.entered_at(item)?;
        if self.already_said(text(item, "id"), since, &body)? {
            return Ok(());
        }
        self.post_comment(json!({ "itemId": text(item, "id"), "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        self.announcers.announce_item(text(item, "id"));
        Ok(())
    }

    /// `settleReviewCriteriaAsks(input)` (EO-213): an item turned away for want of criteria is
    /// refused once, and the ask is taken down once the criteria are there.
    fn settle_review_criteria_asks(
        &self,
        raw: &Value,
        scheduling: PackScheduling<'_>,
    ) -> Outcome<()> {
        let items = raw
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let by_id = |id: &str| items.iter().find(|item| text(item, "id") == id).cloned();
        let asked = RefCell::new(Vec::<String>::new());
        let open = self.store.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT c.id, c.item_id, c.body FROM comment_mentions m JOIN comments c ON c.id = m.comment_id \
                 WHERE m.target_type = 'human' AND m.status = 'open' ORDER BY c.created_at, c.id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        for (comment_id, item_id, body) in open {
            if !super::review_criteria::is_missing_criteria_ask(&body) {
                continue;
            }
            let Some(item) = by_id(&item_id) else {
                continue;
            };
            if super::review_criteria::declares_no_criteria(&item, &self.shape_of(&item)?)? {
                asked.borrow_mut().push(item_id);
                continue;
            }
            comments::dismiss_open_mentions_for_comment(&self.store, &comment_id)?;
            self.announcers.announce_item(&item_id);
        }
        for blocked in self.blockers(raw, scheduling)? {
            let blocker = &blocked["blocker"];
            if text(blocker, "kind") != "no_acceptance_criteria" {
                continue;
            }
            let item = &blocked["item"];
            if asked.borrow().iter().any(|id| id == text(item, "id")) {
                continue;
            }
            let initiation_id = self.workflow_initiation_id(item, REVIEW_ACTION)?;
            let attempt = self.count_attempts(text(item, "id"), &initiation_id)? + 1;
            self.seams.guards.refuse_dispatch(json!({
                "item": item,
                "agent": null,
                "action": REVIEW_ACTION,
                "reason": super::review_criteria::missing_criteria_refusal(item, &self.shape_of(item)?)?,
                "initiationId": initiation_id,
                "attempt": attempt,
            }));
        }
        Ok(())
    }

    /// `shapeOf(item)`: the item type's spec shape, or the empty one (`EMPTY_SPEC_SHAPE`).
    pub(crate) fn shape_of(&self, item: &Value) -> Outcome<Value> {
        Ok(
            crate::core::roles::reads::spec_shape_of_type(&self.store, item.get("typeId"))?
                .unwrap_or_else(|| json!({ "type": "object", "properties": {}, "required": [] })),
        )
    }

    /// `notePullRequestHolds(input)` (EO-781).
    fn note_pull_request_holds(&self, raw: &Value, scheduling: PackScheduling<'_>) -> Outcome<()> {
        for blocked in self.blockers(raw, scheduling)? {
            if text(&blocked["blocker"], "kind") != "dependency_pull_request_pending" {
                continue;
            }
            let item = &blocked["item"];
            let Some(step) = self.step_for_item(item)? else {
                continue;
            };
            let body = super::dispatch_blockers::pull_request_hold_note(
                text(&step, "name"),
                &blocked["blocker"],
            )?;
            self.note_once(item, body)?;
        }
        Ok(())
    }

    /// `noteTouchesHolds(input)` (EO-912).
    fn note_touches_holds(&self, raw: &Value, scheduling: PackScheduling<'_>) -> Outcome<()> {
        for blocked in self.blockers(raw, scheduling)? {
            if text(&blocked["blocker"], "kind") != "touches_overlap" {
                continue;
            }
            let item = &blocked["item"];
            let Some(step) = self.step_for_item(item)? else {
                continue;
            };
            if step.get("offBoard").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let (answers, store) = self.deps();
            let named = super::build_tick_input::named_blocker(
                Deps::new(store, &answers),
                &blocked["blocker"],
            )?;
            if text(&named, "kind") != "touches_overlap" {
                continue;
            }
            let body = super::dispatch_blockers::touches_hold_note(text(&step, "name"), &named)?;
            self.note_once(item, body)?;
        }
        Ok(())
    }

    /// `noteUnrunnableSteps(input)` (EO-875).
    fn note_unrunnable_steps(&self, raw: &Value, scheduling: PackScheduling<'_>) -> Outcome<()> {
        for blocked in self.blockers(raw, scheduling)? {
            let kind = text(&blocked["blocker"], "kind");
            if kind != "no_agent" && kind != "agent_unavailable" {
                continue;
            }
            let item = &blocked["item"];
            let Some(step) = self.step_for_item(item)? else {
                continue;
            };
            if step.get("offBoard").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let body = super::dispatch_blockers::unrunnable_step_note(
                text(&step, "name"),
                &blocked["blocker"],
            )?;
            self.note_once(item, body)?;
        }
        Ok(())
    }

    /// `noteRouteLimitHolds(input)` (EO-921): an item a send-back loop took past its route's
    /// limit is held, and its owner asked, once for each such move.
    async fn note_route_limit_holds(&self, raw: &Value) -> Outcome<()> {
        let holds = raw.get("routeLimitHolds");
        let held: Vec<Value> = crate::core::memory::js::marker_entries(holds, "$map")
            .iter()
            .filter_map(|entry| entry.get(0).cloned())
            .collect();
        if held.is_empty() {
            return Ok(());
        }
        let running: Vec<String> = raw
            .get("activeRuns")
            .and_then(Value::as_array)
            .map(|runs| {
                runs.iter()
                    .map(|run| text(run, "itemId").to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let items = raw
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item_id in held {
            let Some(item_id) = item_id.as_str() else {
                continue;
            };
            let Some(item) = items.iter().find(|item| text(item, "id") == item_id) else {
                continue;
            };
            if running.iter().any(|id| id == item_id) {
                continue;
            }
            let (answers, store) = self.deps();
            let Some(overrun) =
                super::route_limits::route_overrun_for(Deps::new(store, &answers), item)?
            else {
                continue;
            };
            let Some(arrived) = overrun
                .get("traversals")
                .and_then(Value::as_array)
                .and_then(|all| all.last())
            else {
                continue;
            };
            let since = arrived.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
            let said = comments::list_comments_for_item(&self.store, item_id)?
                .iter()
                .any(|comment| {
                    comment
                        .get("createdAt")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        >= since
                        && text(comment, "authorType") == "engine"
                        && text(comment, "kind") == "escalation"
                        && text(comment, "body").starts_with(ROUTE_LIMIT_COMMENT_PREFIX)
                });
            if said {
                continue;
            }
            let step = self.step_for_item(item)?;
            // The installed packs' paragraphs (`routeLimitNotes`), each pack's asked of the pack
            // (`call pack.routeLimit.notes`, F1b); which say something, and the warning for one
            // that failed, the core's (R3). A link that fails leaves the core comment alone.
            let pack_lines: Vec<String> = match self
                .seams
                .pack
                .call(
                    "routeLimit",
                    "notes",
                    json!({ "item": item, "overrun": overrun }),
                    None,
                )
                .await
            {
                Ok(answers) => {
                    let (lines, warnings) = super::route_limits::route_limit_note_lines(&answers);
                    for warning in warnings {
                        eprintln!("{warning}");
                    }
                    lines
                }
                Err(error) => {
                    eprintln!("[eo] a pack's note on a route limit failed: {error}");
                    Vec::new()
                }
            };
            let (answers, store) = self.deps();
            let owner = super::watches::owner_mention(Deps::new(store, &answers), item)?;
            let named = match &step {
                Some(step) => json!({
                    "name": step.get("name").cloned().unwrap_or(Value::Null),
                    "runs": text(step, "type") != "user"
                        && step.get("isTerminal").and_then(Value::as_bool) != Some(true),
                }),
                None => json!({
                    "name": item.get("stepId").filter(|id| !id.is_null()).cloned().unwrap_or_else(|| json!("this step")),
                    "runs": false,
                }),
            };
            self.post_comment(json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "mentions": [owner],
                "parseBodyMentions": false,
                "body": super::route_limits::route_limit_comment(&named, &overrun, &pack_lines),
            }))?;
            self.announcers.announce_item(item_id);
        }
        Ok(())
    }

    // ── reconcile's barrier ──

    /// `reconcile()`: the barrier stands until `reconcileNow` has finished.
    pub fn reconcile(&self) {
        {
            let mut state = self.state.borrow_mut();
            if state.reconciling {
                return;
            }
            state.reconciling = true;
        }
        let me = self.this();
        tokio::task::spawn_local(async move {
            let busy = me.busy();
            if let Err(error) = me.reconcile_now().await {
                me.warn("reconcile failed", &error);
            }
            drop(busy);
            me.state.borrow_mut().reconciling = false;
            me.settled.notify_waiters();
        });
    }

    /// `reconcileNow()`: this device's leases released but those it still runs; the runs a
    /// restart left `queued` or `running` handed to S7's reconcile, when there are any; the
    /// stale sweep.
    async fn reconcile_now(&self) -> Outcome<()> {
        self.release_leases_of_now().await?;
        let active = runs::list_active_runs(&self.store)?;
        let mut stale = Vec::new();
        for run in active.as_array().cloned().unwrap_or_default() {
            if self.is_active(text(&run, "id")) {
                continue;
            }
            let agent = self.agent_of(Some(&run))?;
            if self.held_back(agent.as_ref(), opt_text(&run, "itemId"))? {
                continue;
            }
            stale.push(run);
        }
        if !stale.is_empty() {
            self.seams
                .mentions
                .reconcile_stale(Value::Array(stale))
                .await;
        }
        self.release_stale()?;
        self.settle_own_skill_usage();
        Ok(())
    }

    /// `releaseStale()`: each core kind's sweep; the pack's kinds sweep their own.
    fn release_stale(&self) -> Outcome<()> {
        let has_active_run = |key: &str| self.has_active_run(key);
        for slug in [NONE_KIND, FOLDER_KIND, SCRATCH_KIND] {
            if let Some(kind) = self.core_kind(slug) {
                let (unported, store) = self.deps();
                kind.release(
                    Deps::new(store, &unported),
                    &super::builtins::ReleaseRequest::Stale {
                        has_active_run: &has_active_run,
                    },
                )?;
            }
        }
        let release = self
            .seams
            .pack
            .call("kinds", "releaseStale", json!({}), None);
        tokio::task::spawn_local(async move {
            if let Err(error) = release.await {
                eprintln!("[eo] the pack's workspaces could not be swept: {error}");
            }
        });
        Ok(())
    }
}

pub use super::route_limits::ROUTE_LIMIT_COMMENT_PREFIX;

/// Builds `buildEligibilityInput` alone, for `dispatchBlockerFor`'s callers that have the
/// scheduling at hand.
pub fn eligibility_input(
    supervisor: &Supervisor,
    scheduling: PackScheduling<'_>,
) -> Outcome<Value> {
    let (answers, store) = supervisor.deps();
    build_eligibility_input(
        Deps::new(store, &answers),
        scheduling,
        &supervisor.eligibility()?,
    )
}
