//! S10b: the reviews of quiet assistant chats (EO-788), their held writes, and the notes they
//! committed still to write (`runSupervisor.ts:3050-3955`), behind S5's `Reviews` seam; and the
//! trial loop's listeners on the core's write bus (`trials/loop.ts`'s `installTrialLoop`, whose
//! functions W7c ported in `core::trials::trial_loop`).
//!
//! An `assist` run is not reviewed when it ends: the chat's next message resumes its thread. Once
//! a chat has been quiet for `CHAT_IDLE_BEFORE_REVIEW_MS`, the tick finds it (`reviewQuietChats`,
//! from runs and `run_events`, `memory::quiet_chats`) and reviews each thread's newest run on a
//! fork, holding what the review writes until its turn ends (`supervisor::review`'s `hold`). The
//! skills are saved and the `learning_review` event carrying the notes appended in one synchronous
//! step that last finds the chat quiet; the notes are written after, each under the id the event
//! names, and a note whose write failed is written later from the event
//! (`writeUnwrittenReviewNotes`). A person carrying the chat on cancels the review, and nothing it
//! held is kept. One review at a time, holding a global slot (invariant 10) through `Slots`.
//!
//! What a review may write is what a learning review may (invariant 11): `memory_note` and the
//! skill tools, under a credential naming them alone; it never reaches an agent's tool surface.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use serde_json::{Value, json};

use super::dispatch::RunTurns;
use super::run_supervisor::{ASSIST_ACTION, Answers, Supervisor, opt_text, text};
use super::seams::{LocalFuture, Reviews};
use super::side_call_slots::{AbortController, AbortSignal};
use crate::core::Core;
use crate::core::bus::{Announcement, Kind};
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::unported::{Deps, Unported};

/// `CHAT_IDLE_BEFORE_REVIEW_MS` (`@eo/core`): how long a chat is quiet before it is reviewed.
// recorded-literal: CHAT_IDLE_BEFORE_REVIEW_MS from @eo/core
pub const CHAT_IDLE_BEFORE_REVIEW_MS: i64 = 10 * 60_000;
/// `QUIET_CHAT_LOOK_MS`: how long EO waits to look again after pipeline work kept it from
/// starting a review, and to try a committed note it could not write again.
pub const QUIET_CHAT_LOOK_MS: i64 = 60_000;
/// `REVIEW_NOTE_ATTEMPTS`: how many times in one process a committed note is tried.
pub const REVIEW_NOTE_ATTEMPTS: u32 = 5;
/// `LEARNING_REVIEW_EVENT`.
const LEARNING_REVIEW_EVENT: &str = "learning_review";

/// `HeldNote`: a note a quiet chat's review held, under the id it will be written with.
#[derive(Clone, Debug)]
pub struct HeldNote {
    pub entry_id: String,
    /// The id of the scope it is noted in, as `memory_note` takes it.
    pub scope: String,
    pub text: String,
    pub replaces: Vec<String>,
}

/// `HeldNotes`: the held notes, and every id the review handed out (a JS `Set`).
#[derive(Default, Debug)]
pub struct HeldNotes {
    pub notes: Vec<HeldNote>,
    pub issued: Vec<String>,
}

impl HeldNote {
    /// As the `learning_review` event carries it (`LearningReviewNote`).
    pub fn to_json(&self) -> Value {
        json!({ "id": self.entry_id, "scope": self.scope, "text": self.text, "replaces": self.replaces })
    }
}

/// `QuietReviewHold.settle`: appends the event carrying the notes; whether it was appended.
pub(crate) type Settle = Box<dyn Fn(&Value, &[Value]) -> bool>;

/// `QuietReviewHold`: what a review of a quiet chat is handed — what cancels it, where it says it
/// kept nothing, and what commits what it kept.
pub(crate) struct QuietReviewHold {
    pub signal: AbortSignal,
    /// Asked again as the turn ends, just before it commits.
    pub still_quiet: Box<dyn Fn() -> bool>,
    pub discarded: Cell<bool>,
    /// Set as `settle` is called.
    pub settled: Cell<bool>,
    /// Appends the review's `learning_review` event carrying the notes it commits; whether it was
    /// appended (where not, none of the notes is written).
    pub settle: Settle,
    /// Who writes the committed notes, and counts their failures.
    pub reviews: Rc<SupervisorReviews>,
}

/// `QuietThreadReview`: one review a quiet chat is owed, of the newest run on one thread.
#[derive(Clone, Debug)]
struct QuietThread {
    run_id: String,
    review: String,
    run_ids: Vec<String>,
}

impl QuietThread {
    fn of(value: &Value) -> Self {
        Self {
            run_id: text(value, "runId").to_owned(),
            review: text(value, "review").to_owned(),
            run_ids: value["runIds"]
                .as_array()
                .map(|ids| {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// `QuietChatReview`: a quiet chat's review under way — what cancels it, and the person's
/// messages on the chat when it began.
struct QuietChatReview {
    item_id: String,
    controller: AbortController,
    spoken: Rc<HashSet<String>>,
}

/// The `Reviews` seam's answer.
pub struct SupervisorReviews {
    supervisor: RefCell<Weak<Supervisor>>,
    me: RefCell<Weak<SupervisorReviews>>,
    /// `quietChatReviews`, by chat.
    quiet: RefCell<Vec<QuietChatReview>>,
    /// `settledChats`: chats found owing no review, by the newest `assist` run each had then.
    settled_chats: RefCell<HashMap<String, String>>,
    /// `quietChatLookAt`: at once in a new process.
    look_at: Cell<i64>,
    /// The registry being asked before a look (the TypeScript's look is synchronous; here the
    /// registry is the backend's, asked first, and the look itself is still one synchronous step).
    looking: Cell<bool>,
    /// `writingReviewNotes`.
    writing_notes: RefCell<HashSet<String>>,
    /// `reviewNoteFailures`.
    note_failures: RefCell<HashMap<String, u32>>,
    /// `unwrittenLookAt`: at once in a new process.
    unwritten_look_at: Cell<f64>,
    /// `writingUnwritten !== null`.
    writing_unwritten: Cell<bool>,
}

impl SupervisorReviews {
    pub fn new() -> Rc<Self> {
        let reviews = Rc::new(Self {
            supervisor: RefCell::new(Weak::new()),
            me: RefCell::new(Weak::new()),
            quiet: RefCell::new(Vec::new()),
            settled_chats: RefCell::new(HashMap::new()),
            look_at: Cell::new(0),
            looking: Cell::new(false),
            writing_notes: RefCell::new(HashSet::new()),
            note_failures: RefCell::new(HashMap::new()),
            unwritten_look_at: Cell::new(0.0),
            writing_unwritten: Cell::new(false),
        });
        *reviews.me.borrow_mut() = Rc::downgrade(&reviews);
        reviews
    }

    /// Bound to the supervisor once it is made: its slots count the reviews under way.
    pub fn bind(&self, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
        let me = self.me.borrow().clone();
        supervisor.slots.set_quiet_chats(Rc::new(move || {
            me.upgrade()
                .map_or(0, |reviews| reviews.slots_of_quiet_chat_reviews())
        }));
    }

    fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.borrow().upgrade()
    }

    fn this(&self) -> Option<Rc<Self>> {
        self.me.borrow().upgrade()
    }

    /// `reviewQuietChats()`'s synchronous step, once the registry has been asked: whether the
    /// look may go on, and the chat it starts a review of where one is due.
    fn look(&self, supervisor: &Rc<Supervisor>, at: i64, reviewed: &HashMap<String, bool>) {
        let looked = (|| -> Outcome<()> {
            {
                let state = supervisor.state.borrow();
                if state.shutting_down || state.paused || !self.quiet.borrow().is_empty() {
                    return Ok(());
                }
            }
            let limit = supervisor.limits()?["globalConcurrency"]
                .as_i64()
                .unwrap_or(1);
            if supervisor.slots.slots_of_runs(&supervisor.store)?
                + supervisor.slots.side_calls_reserved()
                >= limit
                || supervisor.has_dispatchable_item()?
            {
                return Ok(());
            }
            let mut soonest = f64::INFINITY;
            for (item_id, newest) in list_newest_run_per_item(supervisor, ASSIST_ACTION)? {
                if self.settled_chats.borrow().get(&item_id) == Some(&newest) {
                    continue;
                }
                let Some(item) = supervisor.get_item(&item_id)? else {
                    continue;
                };
                let scopes = supervisor.turn_memory_scopes(&item)?;
                // A run skipped for its action's setting is accounted for by its own event, and
                // moves no cutoff (EO-911).
                let (reviewed_through, skipped) = learning_review_progress(supervisor, &item_id)?;
                let assist_runs: Vec<Value> = supervisor
                    .list_runs_for_item(&item_id)?
                    .into_iter()
                    .filter(|run| text(run, "action") == ASSIST_ACTION)
                    .collect();
                let answers = ReviewFor {
                    supervisor,
                    item: &item,
                    scopes: &scopes,
                    reviewed,
                };
                let chat = crate::core::memory::quiet_chats::quiet_chat_review(
                    Deps::new(&supervisor.store, &answers),
                    &json!({
                        "runs": assist_runs,
                        "reviewedThrough": reviewed_through,
                        "skipped": skipped,
                        "now": at,
                        "idleMs": CHAT_IDLE_BEFORE_REVIEW_MS,
                    }),
                )?;
                let kind = text(&chat, "kind");
                if kind == "settled" {
                    self.settled_chats
                        .borrow_mut()
                        .insert(item_id.clone(), newest.clone());
                }
                if kind == "waiting"
                    && let Some(due) = chat["dueAt"].as_f64()
                {
                    soonest = soonest.min(due);
                }
                if kind != "due" {
                    continue;
                }
                // Nor is a chat quiet while a message of the person's waits for its answer — one
                // the dispatch has already refused aside.
                let pending = {
                    let (answers, store) = supervisor.deps();
                    super::manual_dispatch::find_pending_responses(
                        Deps::new(store, &answers),
                        &[json!(item_id)],
                    )?
                };
                let mut waits = false;
                for asked in &pending {
                    if !supervisor.already_refused(&item_id, text(asked, "commentId"))? {
                        waits = true;
                        break;
                    }
                }
                if waits {
                    continue;
                }
                let threads: Vec<QuietThread> = chat["threads"]
                    .as_array()
                    .map(|threads| threads.iter().map(QuietThread::of).collect())
                    .unwrap_or_default();
                self.start_quiet_chat_review(supervisor, item, threads)?;
                return Ok(());
            }
            // Nothing due: look again when the soonest waiting chat is, or when an `assist` run
            // next ends — and at least once in an idle time.
            let next = soonest.min((at + CHAT_IDLE_BEFORE_REVIEW_MS) as f64);
            self.look_at.set(next as i64);
            Ok(())
        })();
        if let Err(error) = looked {
            eprintln!("[eo] EO could not look for assistant chats to review: {error}");
        }
    }

    /// What the registry says of each chat's runs that the look will ask `reviewFor` about:
    /// whether the action's learning review is on (EO-911), by item, role and action.
    async fn ask_reviewed(&self, supervisor: &Rc<Supervisor>) -> Outcome<HashMap<String, bool>> {
        let mut asked: HashMap<String, bool> = HashMap::new();
        for (item_id, newest) in list_newest_run_per_item(supervisor, ASSIST_ACTION)? {
            if self.settled_chats.borrow().get(&item_id) == Some(&newest) {
                continue;
            }
            let Some(item) = supervisor.get_item(&item_id)? else {
                continue;
            };
            let (reviewed_through, skipped) = learning_review_progress(supervisor, &item_id)?;
            for run in supervisor.list_runs_for_item(&item_id)? {
                if text(&run, "action") != ASSIST_ACTION
                    || opt_text(&run, "threadId").is_none()
                    || reviewed_through
                        .as_str()
                        .is_some_and(|through| text(&run, "id") <= through)
                    || skipped
                        .as_array()
                        .is_some_and(|ids| ids.contains(&run["id"]))
                {
                    continue;
                }
                let Some(agent) = opt_text(&run, "agentId")
                    .map(|id| supervisor.get_agent(id))
                    .transpose()?
                    .flatten()
                else {
                    continue;
                };
                let key = reviewed_key(&item, &supervisor.defining_role(&item, &agent), &run);
                if asked.contains_key(&key) {
                    continue;
                }
                let answer = supervisor
                    .pack(
                        "registry",
                        "actionLearningReviewed",
                        json!({ "itemId": item_id, "role": supervisor.defining_role(&item, &agent), "action": run["action"] }),
                    )
                    .await?;
                asked.insert(key, answer == json!(true));
            }
        }
        Ok(asked)
    }

    /// `startQuietChatReview(item, threads)`: in the background, holding a global slot.
    fn start_quiet_chat_review(
        &self,
        supervisor: &Rc<Supervisor>,
        item: Value,
        threads: Vec<QuietThread>,
    ) -> Outcome<()> {
        let Some(me) = self.this() else {
            return Ok(());
        };
        let item_id = text(&item, "id").to_owned();
        let controller = AbortController::new();
        let signal = controller.signal();
        let spoken = Rc::new(spoken_on(supervisor, &item_id)?);
        self.quiet.borrow_mut().push(QuietChatReview {
            item_id: item_id.clone(),
            controller,
            spoken: Rc::clone(&spoken),
        });
        let held = Rc::clone(supervisor);
        supervisor.spawn(async move {
            me.review_quiet_chat(&held, &item, &threads, &signal, &spoken)
                .await;
            me.quiet
                .borrow_mut()
                .retain(|review| review.item_id != item_id);
            // Another chat may be owed one too.
            me.look_at.set(held.now());
            // Its slot is free: a side call, a consolidation or a dispatch may take it.
            held.slots.poke();
            held.consolidator.poke();
            held.notify_state_change(false);
        });
        Ok(())
    }

    /// `reviewQuietChat(item, threads, review)`: one turn on a fork of each thread's newest run,
    /// oldest thread first; the threads still to go are left once the chat is carried on.
    async fn review_quiet_chat(
        &self,
        supervisor: &Rc<Supervisor>,
        item: &Value,
        threads: &[QuietThread],
        signal: &AbortSignal,
        spoken: &Rc<HashSet<String>>,
    ) {
        let Some(me) = self.this() else {
            return;
        };
        let item_id = text(item, "id").to_owned();
        for thread in threads {
            if signal.aborted()
                || supervisor.state.borrow().shutting_down
                || chat_carried_on(supervisor, &item_id, spoken)
            {
                return;
            }
            let quiet = {
                let (supervisor, item_id, spoken) = (
                    Rc::downgrade(supervisor),
                    item_id.clone(),
                    Rc::clone(spoken),
                );
                move || {
                    supervisor
                        .upgrade()
                        .is_some_and(|supervisor| !chat_carried_on(&supervisor, &item_id, &spoken))
                }
            };
            let settle = {
                let (supervisor, thread) = (Rc::downgrade(supervisor), thread.clone());
                move |outcome: &Value, notes: &[Value]| {
                    supervisor.upgrade().is_some_and(|supervisor| {
                        record_quiet_review(&supervisor, &thread, outcome, notes)
                    })
                }
            };
            let hold = QuietReviewHold {
                signal: signal.clone(),
                still_quiet: Box::new(quiet),
                discarded: Cell::new(false),
                settled: Cell::new(false),
                settle: Box::new(settle),
                reviews: Rc::clone(&me),
            };
            review_quiet_thread(supervisor, item, thread, &hold).await;
        }
    }

    /// `writeReviewNote(item, runId, note)`: one committed note, under its own id, as the
    /// reviewed run. A failure is said and counted, and the note left to the next look.
    pub(crate) async fn write_review_note(
        &self,
        supervisor: &Supervisor,
        item: &Value,
        run_id: &str,
        note: &Value,
    ) {
        let id = text(note, "id").to_owned();
        if !self.writing_notes.borrow_mut().insert(id.clone()) {
            return;
        }
        let args =
            json!({ "scope": note["scope"], "text": note["text"], "replaces": note["replaces"] });
        let written = supervisor
            .note_memory_as(item, run_id, &args, true, Some(&id))
            .await;
        let failed = match written {
            Ok(answer) if answer["ok"] == json!(true) => None,
            Ok(answer) => Some(text(&answer, "problem").to_owned()),
            Err(error) => Some(error.0),
        };
        if let Some(problem) = failed {
            // Written already: the record took it and the answer was lost.
            let there = supervisor
                .store
                .read(|connection| crate::core::repo::memories::get_memory(connection, &id))
                .ok()
                .flatten()
                .is_some();
            if !there {
                self.review_note_failed(supervisor, run_id, &id, &problem);
            }
        }
        self.writing_notes.borrow_mut().remove(&id);
    }

    /// `reviewNoteFailed(runId, entryId, problem)`.
    fn review_note_failed(
        &self,
        supervisor: &Supervisor,
        run_id: &str,
        entry_id: &str,
        problem: &str,
    ) {
        let failures = {
            let mut counted = self.note_failures.borrow_mut();
            let failures = counted.entry(entry_id.to_owned()).or_insert(0);
            *failures += 1;
            *failures
        };
        let later = if failures < REVIEW_NOTE_ATTEMPTS {
            "EO tries again later"
        } else {
            "EO tries again when it next starts"
        };
        eprintln!(
            "[eo] the review of run {run_id} could not write the note {entry_id} it committed, and {later}: {problem}"
        );
        if failures < REVIEW_NOTE_ATTEMPTS {
            let next = (supervisor.now() + QUIET_CHAT_LOOK_MS) as f64;
            self.unwritten_look_at
                .set(self.unwritten_look_at.get().min(next));
        }
    }
}

/// `reviewQuietThread(item, thread, hold)`: one thread's review, and its event — unless what it
/// held was dropped.
async fn review_quiet_thread(
    supervisor: &Rc<Supervisor>,
    item: &Value,
    thread: &QuietThread,
    hold: &QuietReviewHold,
) {
    let outcome = async {
        let Some(run) = supervisor.get_run(&thread.run_id)? else {
            return Ok::<_, Thrown>(None);
        };
        let agent = opt_text(&run, "agentId")
            .map(|id| supervisor.get_agent(id))
            .transpose()?
            .flatten()
            .ok_or_else(|| Thrown("the agent that ran it is gone".into()))?;
        let current = supervisor
            .get_item(text(item, "id"))?
            .unwrap_or_else(|| item.clone());
        // Asked again before each thread's fork (EO-911): off now, nothing is forked, and each
        // run the review would have covered says why.
        let reviewed = supervisor
            .pack(
                "registry",
                "actionLearningReviewed",
                json!({ "itemId": text(&current, "id"), "role": supervisor.defining_role(&current, &agent), "action": ASSIST_ACTION }),
            )
            .await?;
        if reviewed != json!(true) {
            for run_id in &thread.run_ids {
                supervisor.record_review_skipped(run_id, &thread.review, &agent, ASSIST_ACTION);
            }
            return Ok(None);
        }
        // What a turn of the agent's would be given now: the run's own is not kept once it ends.
        let scope = supervisor.ask("skillRunScope", vec![current.clone()])?;
        let tool_directory = supervisor.prepare_tool_directory(&current, &agent, &scope)?;
        let turns = RunTurns {
            tool_directory: tool_directory.as_ref().map(|(path, _)| path.clone()),
            tool_server_names: tool_directory.map(|(_, names)| names).unwrap_or_default(),
            attachment: Value::Null,
            transition_on_success: None,
        };
        let scopes = supervisor.turn_memory_scopes(&current)?;
        supervisor
            .review_on_fork(
                &run,
                &current,
                &agent,
                &scopes,
                &thread.review,
                &current,
                ASSIST_ACTION,
                &turns,
                Some(hold),
            )
            .await
            .map(Some)
    }
    .await;
    let outcome = match outcome {
        Ok(None) => return,
        Ok(Some(outcome)) => outcome,
        Err(error) => {
            json!({ "kind": "failed", "entryIds": [], "skillIds": [], "reason": format!("The learning review could not be run: {error}"), "forkThreadId": null })
        }
    };
    if hold.discarded.get() || hold.settled.get() {
        return;
    }
    record_quiet_review(supervisor, thread, &outcome, &[]);
}

/// The `learning_review` event a quiet chat's review appends: `learningReviewEvent(outcome,
/// review)` carrying the notes it commits, where it commits any.
pub fn quiet_review_event(outcome: &Value, review: &str, notes: &[Value]) -> Outcome<Value> {
    let mut event = desktop_memory_rs::port::learning_review_event(outcome.clone(), json!(review))
        .map_err(Thrown)?;
    if !notes.is_empty() {
        event["notes"] = Value::Array(notes.to_vec());
    }
    Ok(event)
}

/// `recordQuietReview(thread, outcome, notes)`: how a thread's review ended, as its
/// `learning_review` event carrying the notes it commits. Whether it was appended.
fn record_quiet_review(
    supervisor: &Supervisor,
    thread: &QuietThread,
    outcome: &Value,
    notes: &[Value],
) -> bool {
    match text(outcome, "kind") {
        "fell_back" => eprintln!(
            "[eo] the review of the quiet chat's run {} could not be run, and nothing ran in its place: {}",
            thread.run_id,
            text(outcome, "reason")
        ),
        "failed" => eprintln!(
            "[eo] the review of the quiet chat's run {} failed: {}",
            thread.run_id,
            text(outcome, "reason")
        ),
        _ => {}
    }
    let appended = quiet_review_event(outcome, &thread.review, notes).and_then(|event| {
        supervisor.record.append_run_event(
            &supervisor.store,
            &thread.run_id,
            LEARNING_REVIEW_EVENT,
            &event,
        )
    });
    match appended {
        Ok(()) => true,
        Err(error) => {
            eprintln!(
                "[eo] how the review of the quiet chat's run {} ended could not be recorded, so nothing it held was kept: {error}",
                thread.run_id
            );
            false
        }
    }
}

impl Reviews for SupervisorReviews {
    /// Nothing asks it through the seam: a quiet chat's review is started by the look.
    fn review_quiet_chat(&self, _: Value) -> LocalFuture<Value> {
        Box::pin(async { Value::Null })
    }

    /// `cancelCarriedOnChatReviews()`: the review of a chat the person carried on, cancelled at the
    /// head of every tick, before the tick decides what to dispatch.
    fn cancel_carried_on_chat_reviews(&self) {
        let Some(supervisor) = self.supervisor() else {
            return;
        };
        let carried: Vec<AbortController> = self
            .quiet
            .borrow()
            .iter()
            .filter(|review| {
                !review.controller.signal().aborted()
                    && chat_carried_on(&supervisor, &review.item_id, &review.spoken)
            })
            .map(|review| review.controller.clone())
            .collect();
        for controller in carried {
            controller.abort();
        }
    }

    /// `reviewQuietChats()`: at the end of a tick, once `quietChatLookAt` has come; not while one
    /// is under way, while EO is paused or quitting, or while pipeline work holds or waits for a
    /// slot. Never throws.
    fn review_quiet_chats(&self) {
        let Some(supervisor) = self.supervisor() else {
            return;
        };
        {
            let state = supervisor.state.borrow();
            if !supervisor.options.dispatches
                || state.shutting_down
                || state.paused
                || !self.quiet.borrow().is_empty()
                || self.looking.get()
            {
                return;
            }
        }
        let at = supervisor.now();
        if at < self.look_at.get() {
            return;
        }
        self.look_at.set(at + QUIET_CHAT_LOOK_MS);
        let Some(me) = self.this() else {
            return;
        };
        self.looking.set(true);
        let held = Rc::clone(&supervisor);
        supervisor.spawn(async move {
            let asked = me.ask_reviewed(&held).await;
            me.looking.set(false);
            match asked {
                Ok(reviewed) => me.look(&held, at, &reviewed),
                Err(error) => {
                    eprintln!("[eo] EO could not look for assistant chats to review: {error}");
                }
            }
        });
    }

    /// `writeUnwrittenReviewNotes()`: the notes quiet chats' reviews on this device committed and
    /// that are not written yet, worked out from the events; on the first tick of a process, and
    /// after a write fails.
    fn write_unwritten_review_notes(&self) {
        let Some(supervisor) = self.supervisor() else {
            return;
        };
        if !supervisor.options.dispatches
            || supervisor.state.borrow().shutting_down
            || self.writing_unwritten.get()
        {
            return;
        }
        let at = supervisor.now() as f64;
        if at < self.unwritten_look_at.get() {
            return;
        }
        self.unwritten_look_at.set(f64::INFINITY);
        let work = (|| -> Outcome<Vec<(Value, String, Value)>> {
            let mut work = Vec::new();
            for (run_id, note) in unwritten_review_notes(&supervisor)? {
                // `LearningReviewNoteSchema.safeParse(note)`.
                let Some(id) = parsed_note(&note) else {
                    continue;
                };
                if self.writing_notes.borrow().contains(&id)
                    || self.note_failures.borrow().get(&id).copied().unwrap_or(0)
                        >= REVIEW_NOTE_ATTEMPTS
                {
                    continue;
                }
                let Some(run) = supervisor.get_run(&run_id)? else {
                    continue;
                };
                let Some(item) = supervisor.get_item(text(&run, "itemId"))? else {
                    continue;
                };
                work.push((item, run_id, note));
            }
            Ok(work)
        })();
        let work = match work {
            Ok(work) => work,
            Err(error) => {
                eprintln!("[eo] EO could not look for committed review notes to write: {error}");
                return;
            }
        };
        if work.is_empty() {
            return;
        }
        let Some(me) = self.this() else {
            return;
        };
        self.writing_unwritten.set(true);
        let held = Rc::clone(&supervisor);
        supervisor.spawn(async move {
            for (item, run_id, note) in work {
                if held.state.borrow().shutting_down {
                    break;
                }
                me.write_review_note(&held, &item, &run_id, &note).await;
                tokio::task::yield_now().await;
            }
            me.writing_unwritten.set(false);
        });
    }

    /// `slotsOfQuietChatReviews()`: each under way and not cancelled.
    fn slots_of_quiet_chat_reviews(&self) -> i64 {
        self.quiet
            .borrow()
            .iter()
            .filter(|review| !review.controller.signal().aborted())
            .count() as i64
    }

    /// `noteChatTurnEnded()`: an `assist` run ended, so its chat is owed a review once it has been
    /// quiet for the idle time.
    fn chat_turn_ended(&self) {
        let Some(supervisor) = self.supervisor() else {
            return;
        };
        let due = supervisor.now() + CHAT_IDLE_BEFORE_REVIEW_MS;
        self.look_at.set(self.look_at.get().min(due));
    }

    /// `archiveAfterRun(item)`'s pass (S10d, EO-720): `archiveUnusedSkills` over the project's
    /// reach (`archiveReachOf`: a desktop archives only its own global skills for a project it
    /// moved to the record) under the guardrails as they stand now. What it could not do is said
    /// in a message — through the record seam, which sends one about a project somebody moved to
    /// the organisation's record there (`record.sendMessage`, W8 LB-3) — or left for the next
    /// pass; a failure is reported and the run goes on.
    fn archive_after_run(&self, project_id: &str) -> LocalFuture<()> {
        let Some(supervisor) = self.supervisor() else {
            return Box::pin(std::future::ready(()));
        };
        let project_id = project_id.to_owned();
        Box::pin(async move {
            let store = supervisor.store.as_ref();
            let passed = async {
                let guards = supervisor.read_guards()?;
                let global_only = supervisor.options.runs_where != "server"
                    && store.read(|connection| {
                        crate::core::record::record_role::project_moved_to_the_record(
                            connection,
                            &project_id,
                        )
                    })?;
                let send = |message: &Value| -> LocalFuture<Outcome<Value>> {
                    match supervisor.seams.record.send_message(message) {
                        Some(sending) => sending,
                        None => Box::pin(std::future::ready(crate::core::repo::skills::send_here(
                            store, message,
                        ))),
                    }
                };
                crate::core::repo::skills::archive_unused_skills_sending(
                    store,
                    &project_id,
                    global_only,
                    &json!({
                        "staleAfterRuns": guards["skillStaleAfterRuns"],
                        "archiveAfterRuns": guards["skillArchiveAfterRuns"],
                    }),
                    &send,
                )
                .await
            }
            .await;
            if let Err(error) = passed {
                supervisor.warn("the pass archiving unused agent skills failed", &error);
            }
        })
    }
}

/// `LearningReviewNoteSchema.safeParse(note)`: the note's id where it is one.
/// The note as stored is written whole: its id, scope, text and `replaces`.
fn parsed_note(note: &Value) -> Option<String> {
    let id = note.get("id")?.as_str().filter(|id| !id.is_empty())?;
    note.get("scope")?
        .as_str()
        .filter(|scope| !scope.is_empty())?;
    note.get("text")?.as_str()?;
    let replaces = note.get("replaces")?.as_array()?;
    if !replaces
        .iter()
        .all(|id| id.as_str().is_some_and(|id| !id.is_empty()))
    {
        return None;
    }
    // zod's object strips unknown keys rather than refusing them, so they are not looked at.
    Some(id.to_owned())
}

/// The key `ask_reviewed` answers under.
fn reviewed_key(item: &Value, role: &Value, run: &Value) -> String {
    format!(
        "{}\u{0}{}\u{0}{}",
        text(item, "id"),
        role,
        text(run, "action")
    )
}

/// What `quietChatReview` asks: `reviewFor(run)`, from the registry's answers asked before the
/// look; everything else the supervisor's.
struct ReviewFor<'a> {
    supervisor: &'a Supervisor,
    item: &'a Value,
    scopes: &'a Value,
    reviewed: &'a HashMap<String, bool>,
}

impl Unported for ReviewFor<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if function != "reviewFor" {
            return Answers {
                supervisor: self.supervisor,
            }
            .call(function, args);
        }
        let run = args.first().cloned().unwrap_or(Value::Null);
        // A run whose transcript another device wrote is that device's to review.
        if !run_event_devices(self.supervisor, text(&run, "id"))?.is_empty() {
            return Ok(Value::Null);
        }
        let Some(ran_as) = opt_text(&run, "agentId")
            .map(|id| self.supervisor.get_agent(id))
            .transpose()?
            .flatten()
        else {
            return Ok(Value::Null);
        };
        let key = reviewed_key(
            self.item,
            &self.supervisor.defining_role(self.item, &ran_as),
            &run,
        );
        let Some(reviewed) = self.reviewed.get(&key).copied() else {
            return Ok(Value::Null);
        };
        let asked =
            self.supervisor
                .learning_review_asked(&run, self.item, self.scopes, reviewed)?;
        // Off for the action (EO-911) is still owed: its skip is recorded where its review would
        // have run (`reviewQuietThread`), which asks the setting again then.
        match opt_text(&asked, "skip") {
            Some("action_off") => Ok(asked["review"].clone()),
            Some(_) => Ok(Value::Null),
            None => Ok(asked["review"].clone()),
        }
    }
}

impl Supervisor {
    /// `learningReviewAsked(run, item, agent, action, scopes)`, with the registry's answer of
    /// whether the action is reviewed asked already.
    pub(crate) fn learning_review_asked(
        &self,
        run: &Value,
        item: &Value,
        scopes: &Value,
        reviewed: bool,
    ) -> Outcome<Value> {
        let produce = {
            let (answers, store) = self.deps();
            crate::core::memory::extraction::run_produce(Deps::new(store, &answers), run)?
        };
        desktop_memory_rs::port::learning_review_for(
            run.clone(),
            item.clone(),
            produce,
            scopes.clone(),
            json!(reviewed),
        )
        .map_err(Thrown)
    }

    /// `recordReviewSkipped(runId, review, agent, action)`: a run's `learning_review` event for a
    /// review its action's setting skipped (EO-911). Never throws.
    pub(crate) fn record_review_skipped(
        &self,
        run_id: &str,
        review: &str,
        agent: &Value,
        action: &str,
    ) {
        let appended = desktop_memory_rs::port::learning_review_skipped_event(
            json!(review),
            agent["role"].clone(),
            json!(action),
        )
        .map_err(Thrown)
        .and_then(|event| {
            self.record
                .append_run_event(&self.store, run_id, LEARNING_REVIEW_EVENT, &event)
        });
        if let Err(error) = appended {
            eprintln!(
                "[eo] that the learning review of run {run_id} was skipped could not be recorded: {error}"
            );
        }
    }

    /// `hasDispatchableItem(eligibilityNow())` on the pack's answers of the last tick.
    pub(crate) fn has_dispatchable_item(&self) -> Outcome<bool> {
        let answers = self.last_scheduling.borrow().clone().unwrap_or_default();
        self.with_scheduling(&answers, |scheduling| {
            let (unported, store) = self.deps();
            super::build_tick_input::has_dispatchable_item_of(
                Deps::new(store, &unported),
                scheduling,
                &self.eligibility()?,
            )
        })
    }

    /// `holdNote(item, held, args)` (EO-788): a quiet chat's review's `memory_note`, held to the
    /// rules a note written now is and written when the review ends, under an id of its own the
    /// review may name in a later note's `replaces`. A later note replacing a held one takes its
    /// place, so the first is never written, and retires what the first would have.
    pub(crate) fn hold_note(
        &self,
        item: &Value,
        review: &Rc<RefCell<super::agent_writes::ReviewTurn>>,
        args: &Value,
    ) -> Outcome<Value> {
        let refused = |problem: String| json!({ "ok": false, "code": "MEMORY_NOTE_REFUSED", "problem": problem });
        let scopes = self.turn_memory_scopes(item)?;
        let checked = desktop_memory_rs::port::check_memory_note_args(args.clone(), scopes.clone())
            .map_err(Thrown)?;
        if checked["ok"] != json!(true) {
            return Ok(refused(text(&checked, "problem").to_owned()));
        }
        let asked: Vec<String> = checked["replaces"]
            .as_array()
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let scope_list = Value::Array(
            scopes
                .as_array()
                .map(|scopes| scopes.iter().map(|info| info["scope"].clone()).collect())
                .unwrap_or_default(),
        );
        let scope = &checked["scope"];
        let decided = {
            let mut turn = review.borrow_mut();
            let Some(held) = turn.held_notes.as_mut() else {
                return Ok(refused("This review holds no notes.".into()));
            };
            let mut failed: Option<Thrown> = None;
            let decided = hold_note_in(
                held,
                text(scope, "id"),
                text(&checked, "body"),
                &asked,
                |external| {
                    self.store
                        .read(|connection| {
                            crate::core::repo::memories::supersede_problem(
                                connection,
                                external,
                                &scope_list,
                            )
                        })
                        .unwrap_or_else(|error| {
                            failed = Some(error);
                            None
                        })
                },
                || self.store.new_id(),
            );
            if let Some(error) = failed {
                return Err(error);
            }
            decided
        };
        let entry_id = match decided {
            Ok(entry_id) => entry_id,
            Err(problem) => return Ok(refused(problem)),
        };
        let named = scopes.as_array().and_then(|scopes| {
            scopes
                .iter()
                .find(|info| {
                    info["scope"]["kind"] == scope["kind"] && info["scope"]["id"] == scope["id"]
                })
                .and_then(|info| info["name"].as_str())
        });
        let kind = if text(scope, "kind") == "project" {
            "Project"
        } else {
            "Workspace"
        };
        let title = format!(
            "{kind}: {} (scope {})",
            named.unwrap_or(text(scope, "id")),
            text(scope, "id")
        );
        let active = self.ask("activeMemoriesIn", vec![json!([scope])])?;
        let closest = crate::core::memory::duplicates::closest_entries(
            text(&checked, "body"),
            active.as_array().map(Vec::as_slice).unwrap_or_default(),
        );
        let answer =
            desktop_memory_rs::port::closest_entries_answer(json!(entry_id), Value::Array(closest))
                .map_err(Thrown)?;
        Ok(json!({
            "ok": true,
            "text": format!("EO will note this in the memory of {title} when this review ends. {answer}"),
            "data": { "entryId": entry_id, "scope": { "kind": scope["kind"], "id": scope["id"] } },
        }))
    }
}

/// `holdNoteIn(held, checked, supersede, mint)`: whether a quiet chat's review may hold this note,
/// and where it may, the note held under a new id (`Ok`), taking the place of the held notes it
/// replaces; the refusal's sentence otherwise. Pure but for `held` and the two callbacks: what a
/// note written now would be refused for replacing (`supersedeProblem`), and the id to hold it
/// under.
pub fn hold_note_in(
    held: &mut HeldNotes,
    scope: &str,
    body: &str,
    asked: &[String],
    mut supersede: impl FnMut(&[String]) -> Option<String>,
    mint: impl FnOnce() -> String,
) -> Result<String, String> {
    let replacing: Vec<HeldNote> = held
        .notes
        .iter()
        .filter(|note| asked.contains(&note.entry_id))
        .cloned()
        .collect();
    let replaced = |id: &str| replacing.iter().any(|note| note.entry_id == id);
    // An id of this review's own that a later note already replaced is gone, as a retired entry
    // is.
    if let Some(gone) = asked
        .iter()
        .find(|id| held.issued.contains(id) && !replaced(id))
    {
        return Err(format!(
            "The memory entry \"{gone}\" was already replaced by a later note of this review, so there is nothing for the note to replace. The note was not written."
        ));
    }
    // The entries it replaces that are not held notes, held to the rules a note written now is
    // (EO-594), and to none being retired already by another held note it leaves standing.
    let external: Vec<String> = asked
        .iter()
        .filter(|id| !held.issued.contains(id))
        .cloned()
        .collect();
    if let Some(claimed) = external.iter().find(|id| {
        held.notes
            .iter()
            .any(|note| !replaced(&note.entry_id) && note.replaces.contains(id))
    }) {
        return Err(format!(
            "The memory entry \"{claimed}\" is already replaced by an earlier note of this review, so there is nothing for the note to replace. The note was not written."
        ));
    }
    if let Some(problem) = supersede(&external) {
        return Err(problem);
    }
    // A held note it replaces is never written, so what that one would have retired is retired by
    // this one instead.
    held.notes.retain(|note| !replaced(&note.entry_id));
    let entry_id = mint();
    held.issued.push(entry_id.clone());
    let mut replaces: Vec<String> = Vec::new();
    for id in external
        .iter()
        .chain(replacing.iter().flat_map(|note| note.replaces.iter()))
    {
        if !replaces.contains(id) {
            replaces.push(id.clone());
        }
    }
    held.notes.push(HeldNote {
        entry_id: entry_id.clone(),
        scope: scope.to_owned(),
        text: body.to_owned(),
        replaces,
    });
    Ok(entry_id)
}

/// `spokenOn(itemId)`: the ids of the person's messages on an item.
fn spoken_on(supervisor: &Supervisor, item_id: &str) -> Outcome<HashSet<String>> {
    Ok(
        comments::list_comments_for_item(&supervisor.store, item_id)?
            .iter()
            .filter(|comment| text(comment, "authorType") == "human")
            .map(|comment| text(comment, "id").to_owned())
            .collect(),
    )
}

/// `chatCarriedOn(itemId, spoken)`: a message from the person since, or a run of its own queued
/// or going. A read that fails is said, and the chat taken as still quiet.
fn chat_carried_on(supervisor: &Supervisor, item_id: &str, spoken: &HashSet<String>) -> bool {
    let carried = (|| -> Outcome<bool> {
        if runs::active_run_for_item(&supervisor.store, item_id)?.is_some() {
            return Ok(true);
        }
        Ok(
            comments::list_comments_for_item(&supervisor.store, item_id)?
                .iter()
                .any(|comment| {
                    text(comment, "authorType") == "human" && !spoken.contains(text(comment, "id"))
                }),
        )
    })();
    carried.unwrap_or_else(|error| {
        eprintln!("[eo] whether a chat was carried on could not be read: {error}");
        false
    })
}

/// `listNewestRunPerItem(db, action)`: the newest run of an action on each item that has one.
fn list_newest_run_per_item(
    supervisor: &Supervisor,
    action: &str,
) -> Outcome<Vec<(String, String)>> {
    supervisor.store.read(|connection| {
        let mut statement = connection
            .prepare("select item_id, max(id) from runs where action = ?1 group by item_id")?;
        let rows = statement.query_map([action], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect()
    })
}

/// `learningReviewProgress(db, itemId)`: the newest run whose review ran (by id), and the runs
/// whose event records a skip (EO-911), as the quiet-chat review takes them (`skipped` an array
/// standing for the `Set`).
fn learning_review_progress(supervisor: &Supervisor, item_id: &str) -> Outcome<(Value, Value)> {
    let rows: Vec<(String, Option<String>)> = supervisor.store.read(|connection| {
        let mut statement = connection.prepare(
            "select run_id, payload from run_events where type = 'learning_review' and run_id in (select id from runs where item_id = ?1)",
        )?;
        let rows = statement.query_map([item_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    })?;
    let mut through: Option<String> = None;
    let mut skipped: Vec<Value> = Vec::new();
    for (run_id, payload) in rows {
        let outcome = payload
            .as_deref()
            .and_then(|payload| serde_json::from_str::<Value>(payload).ok())
            .and_then(|payload| payload.get("outcome").cloned());
        if outcome == Some(json!("skipped")) {
            if !skipped.contains(&json!(run_id)) {
                skipped.push(json!(run_id));
            }
        } else if through.as_ref().is_none_or(|through| run_id > *through) {
            through = Some(run_id);
        }
    }
    Ok((json!(through), Value::Array(skipped)))
}

/// `runEventDevices(db, runId)`: which devices wrote a run's transcript, as the record holds it.
fn run_event_devices(supervisor: &Supervisor, run_id: &str) -> Outcome<Vec<String>> {
    supervisor.store.read(|connection| {
        let mut statement = connection.prepare(
            "select distinct device_id from run_events where run_id = ?1 and device_id is not null",
        )?;
        let rows = statement.query_map([run_id], |row| row.get::<_, String>(0))?;
        rows.collect()
    })
}

/// `unwrittenReviewNotes(db)`: the notes this device's quiet chats' reviews committed and no
/// entry here has yet, each with the run it reviewed, in the order committed.
fn unwritten_review_notes(supervisor: &Supervisor) -> Outcome<Vec<(String, Value)>> {
    let rows: Vec<(String, String)> = supervisor.store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT e.run_id AS runId, n.value AS note FROM run_events e, json_each(e.payload, '$.notes') n WHERE e.type = 'learning_review' AND e.device_id IS NULL AND json_extract(n.value, '$.id') NOT IN (SELECT id FROM memories) ORDER BY e.run_id, e.seq, n.key",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    })?;
    Ok(rows
        .into_iter()
        .map(|(run_id, note)| (run_id, serde_json::from_str(&note).unwrap_or(Value::Null)))
        .collect())
}

// ── The trial loop (EO-586) ──

/// What the trial loop's functions ask: the engine's nudge, and everything else the supervisor's.
struct TrialLoopAnswers<'a> {
    supervisor: &'a Supervisor,
}

impl Unported for TrialLoopAnswers<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if function == "engine.notifyStateChange" {
            // A listener's nudge from outside the loop, observed as the core's channels' are (F1).
            self.supervisor.state_changed(false);
            return Ok(eo_js::undefined_value());
        }
        Answers {
            supervisor: self.supervisor,
        }
        .call(function, args)
    }
}

/// `installTrialLoop(db, deps)` on the core's write bus (rust/W7D.md, S10b): every move, for a
/// trial item reaching a terminal step or a person's step, and every comment, for a trial item
/// parking or failing past its attempts — the core's own writes and the backend's alike, so the
/// backend installs no listeners of its own while the core owns the loop.
pub fn install_trial_loop(core: &Rc<Core>, supervisor: &Rc<Supervisor>) {
    let weak = Rc::downgrade(supervisor);
    let _ = core
        .bus
        .subscribe_ahead(Kind::TransitionApplied, move |announcement| {
            let (Some(supervisor), Announcement::TransitionApplied { transition }) =
                (weak.upgrade(), announcement)
            else {
                return Ok(());
            };
            let answers = TrialLoopAnswers {
                supervisor: &supervisor,
            };
            crate::core::trials::trial_loop::on_transition_applied(
                Deps::new(&supervisor.store, &answers),
                transition,
            )
            .map_err(|error| error.0)
        });
    let weak = Rc::downgrade(supervisor);
    let _ = core
        .bus
        .subscribe_ahead(Kind::CommentPosted, move |announcement| {
            let (
                Some(supervisor),
                Announcement::CommentPosted {
                    comment_id,
                    stays_here,
                    ends_run,
                },
            ) = (weak.upgrade(), announcement)
            else {
                return Ok(());
            };
            let Some(comment) =
                comments::get_comment(&supervisor.store, comment_id).map_err(|error| error.0)?
            else {
                return Ok(());
            };
            let answers = TrialLoopAnswers {
                supervisor: &supervisor,
            };
            crate::core::trials::trial_loop::on_comment_posted(
                Deps::new(&supervisor.store, &answers),
                &comment,
                &json!({ "staysHere": stays_here, "endsRun": ends_run }),
            )
            .map_err(|error| error.0)
        });
}
