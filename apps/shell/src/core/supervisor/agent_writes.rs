//! What an agent asks to write over the bridge (`runSupervisor.ts:2780-3014`, EO-543): the turns
//! being read (`liveTurns`), `handleAgentWrite`, `reviewWrite`, `noteMemory`, `checkoutForAgent`
//! and `readSkillForAgent`; and the bridge itself as the spine's [`WriteBridge`] seam, on the
//! core's listener (`core::mcp::write_bridge`).
//!
//! A write is made as the turn this process is reading on that item, held to that turn's rules
//! as they are now (invariant 5), and answered with what happened — which is what the tool answers
//! the agent, so "written" is only ever said of something that was. A write from a turn nobody is
//! reading (one given up on, a process that outlived its run) finds nothing to be made as, and is
//! refused.
//!
//! **Invariant 9.** A blocking comment ends the turn as it is posted: [`LiveTurn::end`] wakes the
//! reader (`processStream`) whatever the backend is doing, the reader interrupts the turn and
//! drains it for its accounting, and the run ends `awaiting_input` in
//! [`Supervisor::end_escalated_run`], which lets go of the turn's reader and process tree in the
//! same function that writes the status. Nothing waits on the person.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use serde_json::{Value, json};
use tokio::sync::Notify;

use super::run_attachments::{AttachRunFiles, RunFileStore, attach_run_files};
use super::run_supervisor::{Supervisor, text};
use super::seams::{LocalFuture, WriteBridge};
use crate::core::mcp::write_bridge::{
    self, AgentWriteHandler, SKILL_WRITE_TOOLS, Secret, refused, skill_tool_not_served,
};
use crate::core::memory::review_skills::ReviewSkillState;
use crate::core::providers::client::HostTurn;
use crate::core::roles::module_change_proposals::{
    ModuleChangeStaging, default_module_staging_root,
};
use crate::core::store::run_events::RunEventBuffer;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

const COMMENT_TOOL_NAME: &str = "comment";
const ATTACHMENT_ADD_TOOL_NAME: &str = "attachment_add";
const MEMORY_NOTE_TOOL_NAME: &str = "memory_note";
const REPOSITORY_CHECKOUT_TOOL_NAME: &str = "repository_checkout";
const SKILL_READ_TOOL_NAME: &str = "skill_read";
/// `WORKTREE_SKILLS_PATH`: where a worktree is handed its skills' files.
const WORKTREE_SKILLS_PATH: &str = ".agent/skills";

/// A turn `processStream` is reading, as the bridge finds it (`LiveTurn`).
pub(crate) struct LiveTurn {
    pub item: Value,
    pub agent: Value,
    /// Where the turn may attach files from, or `None` where it has none.
    pub attach_from: Option<Value>,
    /// The run's own buffer: its lines so far are written down before what it writes (EO-482).
    buffer: Rc<RefCell<RunEventBuffer>>,
    /// Set once a blocking comment has ended the turn: no write is made for it after that.
    ended: Cell<bool>,
    wake: Notify,
}

impl LiveTurn {
    /// `end()`: the turn is over, and its reader is woken by this rather than by the backend.
    pub fn end(&self) {
        self.ended.set(true);
        self.wake.notify_one();
    }

    pub fn has_ended(&self) -> bool {
        self.ended.get()
    }

    /// Resolves once [`Self::end`] has been called (`turnEnded`).
    pub async fn ended(&self) {
        while !self.ended.get() {
            self.wake.notified().await;
        }
    }
}

/// A learning review under way, by the run it reviews (EO-717): its item, the entries its
/// `memory_note` calls wrote, in order, and what its skill tools have read and written (EO-718).
pub(crate) struct ReviewTurn {
    pub item_id: String,
    pub entry_ids: Vec<String>,
    pub skills: ReviewSkillState,
}

/// The bridge's state on the supervisor: the turns being read, the reviews under way, and the
/// module-change staging areas.
#[derive(Default)]
pub(crate) struct Writes {
    live_turns: Vec<(String, Rc<LiveTurn>)>,
    review_turns: Vec<(String, Rc<RefCell<ReviewTurn>>)>,
    staging: Option<Rc<ModuleChangeStaging>>,
    /// `<userData>/attachments`: where `attachment_add`'s files are kept.
    files: Option<Rc<RunFileStore>>,
}

/// Takes a turn off `liveTurns` when its reading ends, however it ends.
pub(crate) struct LiveTurnGuard {
    supervisor: Weak<Supervisor>,
    run_id: String,
    live: Rc<LiveTurn>,
}

impl Drop for LiveTurnGuard {
    fn drop(&mut self) {
        if let Some(supervisor) = self.supervisor.upgrade()
            && let Ok(mut state) = supervisor.state.try_borrow_mut()
        {
            state
                .writes
                .live_turns
                .retain(|(run_id, live)| !(*run_id == self.run_id && Rc::ptr_eq(live, &self.live)));
        }
    }
}

impl std::ops::Deref for LiveTurnGuard {
    type Target = LiveTurn;
    fn deref(&self) -> &LiveTurn {
        &self.live
    }
}

/// A learning review registered for the span of its fork (`reviewTurns.set` / `delete`).
pub(crate) struct ReviewTurnGuard {
    supervisor: Weak<Supervisor>,
    run_id: String,
    pub review: Rc<RefCell<ReviewTurn>>,
}

impl Drop for ReviewTurnGuard {
    fn drop(&mut self) {
        if let Some(supervisor) = self.supervisor.upgrade()
            && let Ok(mut state) = supervisor.state.try_borrow_mut()
        {
            state.writes.review_turns.retain(|(run_id, review)| {
                !(*run_id == self.run_id && Rc::ptr_eq(review, &self.review))
            });
        }
    }
}

fn write_failed(error: &Thrown) -> Value {
    refused(
        "WRITE_FAILED",
        format!("EO could not write it, so nothing was written: {}", error.0),
    )
}

impl Supervisor {
    /// `liveTurns.set(runId, live)`: this turn, as the bridge finds it while it is read.
    pub(crate) fn open_live_turn(
        &self,
        run_id: &str,
        item: &Value,
        agent: &Value,
        buffer: &Rc<RefCell<RunEventBuffer>>,
    ) -> LiveTurnGuard {
        let attach_from = self
            .get_run(run_id)
            .ok()
            .flatten()
            .and_then(|run| self.attach_source_of(item, &run).ok().flatten());
        let live = Rc::new(LiveTurn {
            item: item.clone(),
            agent: agent.clone(),
            attach_from,
            buffer: Rc::clone(buffer),
            ended: Cell::new(false),
            wake: Notify::new(),
        });
        self.state
            .borrow_mut()
            .writes
            .live_turns
            .push((run_id.to_owned(), Rc::clone(&live)));
        LiveTurnGuard {
            supervisor: self.me.clone(),
            run_id: run_id.to_owned(),
            live,
        }
    }

    /// `reviewTurns.set(run.id, review)`: a learning review's writes are made as this review.
    pub(crate) fn open_review_turn(
        &self,
        run_id: &str,
        item_id: &str,
        skills: ReviewSkillState,
    ) -> ReviewTurnGuard {
        let review = Rc::new(RefCell::new(ReviewTurn {
            item_id: item_id.to_owned(),
            entry_ids: Vec::new(),
            skills,
        }));
        self.state
            .borrow_mut()
            .writes
            .review_turns
            .push((run_id.to_owned(), Rc::clone(&review)));
        ReviewTurnGuard {
            supervisor: self.me.clone(),
            run_id: run_id.to_owned(),
            review,
        }
    }

    /// Where `attachment_add`'s files are kept (`<userData>/attachments`), and where module
    /// changes are staged (`<userData>/module-staging`, swept now: no run can hold one at start).
    pub(crate) fn set_write_roots(&self, files: PathBuf, staging: PathBuf) {
        let staging = Rc::new(ModuleChangeStaging::new(staging));
        staging.sweep();
        let mut state = self.state.borrow_mut();
        state.writes.files = Some(Rc::new(RunFileStore { root: files }));
        state.writes.staging = Some(staging);
    }

    /// The module-change staging areas (EO-813): the profile's, or the default root's.
    fn module_staging(&self) -> Rc<ModuleChangeStaging> {
        let mut state = self.state.borrow_mut();
        Rc::clone(state.writes.staging.get_or_insert_with(|| {
            Rc::new(ModuleChangeStaging::new(default_module_staging_root()))
        }))
    }

    /// `moduleStaging.releaseRun(runId)`: a run's staging areas go when it ends; what it froze stays.
    pub(crate) fn release_module_staging(&self, run_id: &str) {
        let staging = self.state.borrow().writes.staging.clone();
        if let Some(staging) = staging {
            staging.release_run(run_id);
        }
    }

    /// `handleAgentWrite(itemId, request, writes)`.
    pub(crate) async fn handle_agent_write(
        &self,
        item_id: &str,
        request: &Value,
        writes: Option<Vec<String>>,
    ) -> Value {
        // A credential minted for some writes alone is a learning review's (EO-717), and is made
        // as that review, never as a run's turn.
        if let Some(writes) = writes {
            return self.review_write(item_id, request, &writes).await;
        }
        let found = self
            .state
            .borrow()
            .writes
            .live_turns
            .iter()
            .find(|(_, turn)| text(&turn.item, "id") == item_id)
            .map(|(run_id, turn)| (run_id.clone(), Rc::clone(turn)));
        let Some((run_id, turn)) = found else {
            return refused(
                "NO_RUN",
                "No run of this desktop's is working on this item now, so nothing was written.",
            );
        };
        if turn.has_ended() {
            return refused(
                "RUN_ENDED",
                "Your run has already ended on the comment you posted, so nothing more was written. Stop working now.",
            );
        }
        let item = match self.get_item(item_id) {
            Ok(Some(item)) => item,
            Ok(None) => {
                return refused(
                    "NO_RUN",
                    "EO no longer has the item this run is on, so nothing was written.",
                );
            }
            Err(error) => return write_failed(&error),
        };
        let tool = text(request, "tool").to_owned();
        let args = request.get("args").cloned().unwrap_or(Value::Null);
        let made = async {
            // The run's lines so far, written down before what it writes (EO-482).
            turn.buffer.borrow_mut().flush(&self.store)?;
            match tool.as_str() {
                COMMENT_TOOL_NAME => {
                    let (answers, store) = self.deps();
                    let outcome = super::agent_comments::write_agent_comment(
                        Deps::new(store, &answers),
                        &json!({ "itemId": item["id"], "runId": run_id, "agentId": turn.agent["id"] }),
                        &args,
                    )?;
                    // A blocking comment ends the turn as it is posted (invariant 9): the reader
                    // is woken here, not by anything the backend goes on to say about the call.
                    if outcome["ends"] == json!(true) {
                        turn.end();
                    }
                    Ok(outcome["answer"].clone())
                }
                ATTACHMENT_ADD_TOOL_NAME => {
                    let files = self.state.borrow().writes.files.clone();
                    let directory = turn
                        .attach_from
                        .as_ref()
                        .and_then(|source| source.get("directory"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    attach_run_files(&AttachRunFiles {
                        store: &self.store,
                        files: files.as_deref(),
                        item_id,
                        run_id: &run_id,
                        agent_id: text(&turn.agent, "id"),
                        directory: directory.as_deref(),
                        args: &args,
                    })
                }
                MEMORY_NOTE_TOOL_NAME => self.note_memory(&item, &run_id, &args, false),
                REPOSITORY_CHECKOUT_TOOL_NAME => self.checkout_for_agent(&item, &args).await,
                SKILL_READ_TOOL_NAME => Ok(self.read_skill_for_agent(&run_id, &args)),
                // Answered for this run on this conversation (EO-813); the staging refuses a run
                // in any other room, and never touches the module.
                "module_change_prepare" => {
                    self.module_staging()
                        .prepare(&self.store, item_id, &run_id, &args)
                }
                "module_change_edit" => {
                    self.module_staging()
                        .edit(&self.store, item_id, &run_id, &args)
                }
                "module_change_freeze" => {
                    let (answers, store) = self.deps();
                    self.module_staging().freeze(
                        Deps::new(store, &answers),
                        item_id,
                        &run_id,
                        &args,
                    )
                }
                // The learning review's alone (EO-718): refused on a run's turn, nothing read or
                // written.
                other if SKILL_WRITE_TOOLS.contains(&other) => {
                    Ok(refused("TOOL_NOT_SERVED", skill_tool_not_served(other)))
                }
                other => Ok(refused(
                    "TOOL_NOT_SERVED",
                    format!("This turn is not served {other}, so nothing was written."),
                )),
            }
        };
        match made.await {
            Ok(answer) => answer,
            Err(error) => write_failed(&error),
        }
    }

    /// `readSkillForAgent(runId, args)` (EO-721): the instructions of a skill this run was given,
    /// by slug, and where its supporting files are — or a refusal naming the skills it was given.
    fn read_skill_for_agent(&self, run_id: &str, args: &Value) -> Value {
        let slug = match args {
            Value::Object(fields) if fields.len() == 1 => fields
                .get("slug")
                .and_then(Value::as_str)
                .map(crate::ported::js_trim)
                .filter(|slug| !slug.is_empty()),
            _ => None,
        };
        let Some(slug) = slug else {
            return refused(
                "INVALID_ARGUMENT",
                "skill_read takes `slug`, a skill's name as your prompt lists it, and nothing else.",
            );
        };
        let given = self.state.borrow().run_skills.get(run_id).cloned();
        let mut slugs: Vec<String> = given
            .as_ref()
            .map(|(by_slug, _)| by_slug.iter().map(|(slug, _)| slug.clone()).collect())
            .unwrap_or_default();
        slugs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let skill_id = given.as_ref().and_then(|(by_slug, _)| {
            by_slug
                .iter()
                .find(|(known, _)| known == slug)
                .map(|(_, id)| id.clone())
        });
        let skill = skill_id.and_then(|id| skill_for_read(&self.store, &id).ok().flatten());
        let Some(skill) = skill else {
            let which = if slugs.is_empty() {
                "EO gave this run no skills".to_owned()
            } else {
                format!(
                    "The skills EO gave this run are {}",
                    slugs
                        .iter()
                        .map(|slug| format!("`{slug}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return refused(
                "SKILL_NOT_GIVEN",
                format!(
                    "EO did not give this run a skill called `{slug}`, so nothing was loaded. {which}."
                ),
            );
        };
        let (said, data) = skill_read_answer(&skill);
        json!({ "ok": true, "text": said, "data": data })
    }

    /// `reviewWrite(itemId, request, writes)` (EO-717): `memory_note` made as the reviewed run and
    /// marked as extracted, and the skill tools answered for this review (EO-718). Anything else
    /// is refused, whatever the credential says.
    async fn review_write(&self, item_id: &str, request: &Value, writes: &[String]) -> Value {
        let tool = text(request, "tool").to_owned();
        let skill_tool = SKILL_WRITE_TOOLS.contains(&tool.as_str());
        if (tool != MEMORY_NOTE_TOOL_NAME && !skill_tool) || !writes.contains(&tool) {
            return refused(
                "TOOL_NOT_SERVED",
                format!("This turn is not served {tool}, so nothing was written."),
            );
        }
        let found = self
            .state
            .borrow()
            .writes
            .review_turns
            .iter()
            .find(|(_, review)| review.borrow().item_id == item_id)
            .map(|(run_id, review)| (run_id.clone(), Rc::clone(review)));
        let Some((run_id, review)) = found else {
            return refused(
                "NO_RUN",
                "No learning review of this desktop's is under way on this item now, so nothing was written.",
            );
        };
        let item = match self.get_item(item_id) {
            Ok(Some(item)) => item,
            Ok(None) => {
                return refused(
                    "NO_RUN",
                    "EO no longer has the item this run is on, so nothing was written.",
                );
            }
            Err(error) => return write_failed(&error),
        };
        let args = request.get("args").cloned().unwrap_or(Value::Null);
        let made = (|| -> Outcome<Value> {
            if skill_tool {
                // The body limit as it stands at this write (EO-792).
                let max = self.read_guards()?["skillMaxBodyChars"]
                    .as_f64()
                    .unwrap_or(f64::NAN);
                let (answers, store) = self.deps();
                let mut review = review.borrow_mut();
                return crate::core::memory::review_skills::answer_review_skill_tool(
                    Deps::new(store, &answers),
                    &mut review.skills,
                    &tool,
                    &args,
                    &json!(self.now()),
                    max,
                );
            }
            let answer = self.note_memory(&item, &run_id, &args, true)?;
            if answer["ok"] == json!(true)
                && let Some(entry_id) = answer["data"]["entryId"].as_str()
            {
                review.borrow_mut().entry_ids.push(entry_id.to_owned());
            }
            Ok(answer)
        })();
        made.unwrap_or_else(|error| write_failed(&error))
    }

    /// `checkoutForAgent(item, args)` (EO-633): a reference checkout made by the kind that lends
    /// one — the item's own, or any installed kind that can — asked of the pack, whose kinds are
    /// Node's until W8.
    async fn checkout_for_agent(&self, item: &Value, args: &Value) -> Outcome<Value> {
        let field = |fields: &serde_json::Map<String, Value>, key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .map(crate::ported::js_trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let parsed = match args {
            Value::Object(fields)
                if fields
                    .keys()
                    .all(|key| key == "repository" || key == "branch") =>
            {
                field(fields, "repository").zip(field(fields, "branch"))
            }
            _ => None,
        };
        let Some((repository, branch)) = parsed else {
            return Ok(refused(
                "INVALID_ARGUMENT",
                "repository_checkout takes `repository`, a repository's name as your prompt lists it, and `branch`, and nothing else.",
            ));
        };
        let slug = self.kind_slug(item)?;
        let outcome = self
            .pack(
                "kinds",
                "referenceCheckout",
                json!({ "slug": slug, "itemId": item["id"], "repository": repository, "branch": branch }),
            )
            .await?;
        if outcome.is_null() {
            return Ok(refused(
                "REPOSITORY_CHECKOUT_REFUSED",
                "Nothing installed in EO can check out a repository, so nothing was checked out.",
            ));
        }
        if outcome["ok"] != json!(true) {
            return Ok(refused(
                "REPOSITORY_CHECKOUT_REFUSED",
                text(&outcome, "reason"),
            ));
        }
        let checkout = &outcome["checkout"];
        let (path, commit, source, repository, branch) = (
            text(checkout, "path"),
            text(checkout, "commit"),
            text(checkout, "source"),
            text(checkout, "repository"),
            text(checkout, "branch"),
        );
        let from = if source == "remote" {
            format!("the commit `{branch}` points to on {repository}'s remote, fetched just now")
        } else {
            format!(
                "the commit of {repository}'s local branch `{branch}`, because its remote has no branch of that name"
            )
        };
        Ok(json!({
            "ok": true,
            "text": format!("EO checked out `{branch}` of {repository} at {path}, detached at {commit}: {from}. It is for reading; EO removes it when this ticket is finished."),
            "data": { "path": path, "commit": commit, "source": source, "repository": repository, "branch": branch },
        }))
    }

    /// `memoryOnRecord(item)`: the item's project is kept by the organisation's record (EO-482).
    fn memory_on_record(&self, item: &Value) -> Outcome<bool> {
        if self.options.runs_where == "server" {
            return Ok(false);
        }
        let Some(project_id) = item["projectId"].as_str() else {
            return Ok(false);
        };
        self.store.read(|connection| {
            connection
                .query_row(
                    "SELECT managed_at FROM projects WHERE id = ?1",
                    [project_id],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .map(|managed| managed.is_some())
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(false),
                    other => Err(other),
                })
        })
    }

    /// `noteMemory(item, runId, args, extracted)` (EO-479, EO-543): the note rules applied against
    /// the scopes the item has now, the entry written with the run as its source through the
    /// record that holds the project, and the active entries closest to it named (EO-611).
    pub(crate) fn note_memory(
        &self,
        item: &Value,
        run_id: &str,
        args: &Value,
        extracted: bool,
    ) -> Outcome<Value> {
        let scopes = self.turn_memory_scopes(item)?;
        let on_record = self.memory_on_record(item)?;
        let say = |problem: &str| {
            if on_record {
                format!("The note was not saved. {problem}")
            } else {
                problem.to_owned()
            }
        };
        // `writeMemoryNote`: the rules, then the record's `writeMemory`.
        let checked = desktop_memory_rs::port::check_memory_note_args(args.clone(), scopes.clone())
            .map_err(Thrown)?;
        if checked["ok"] != json!(true) {
            return Ok(refused(
                "MEMORY_NOTE_REFUSED",
                say(text(&checked, "problem")),
            ));
        }
        if on_record {
            panic!(
                "record.writeMemory on the organisation's record is not wired in Rust yet (rust/W7D.md, S12)"
            );
        }
        let mut request = json!({ "op": "note", "item": item, "runId": run_id, "scope": checked["scope"], "body": checked["body"] });
        if extracted {
            request["extracted"] = json!(true);
        }
        let replaces = checked["replaces"].as_array().cloned().unwrap_or_default();
        if !replaces.is_empty() {
            request["replaces"] = Value::Array(replaces);
            request["scopes"] = Value::Array(
                scopes
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|info| info["scope"].clone())
                    .collect(),
            );
        }
        request["now"] = json!(self.now());
        // The local record's `writeMemory`: `applyMemoryWrite(db, request, A_PERSON)`, a throw
        // answered as a note not written.
        let written = {
            let (answers, store) = self.deps();
            crate::core::memory::writes::apply_memory_write(
                Deps::new(store, &answers),
                &request,
                &json!({ "type": "person", "personId": null }),
                None,
            )
        };
        let written = written.unwrap_or_else(|error| {
            json!({ "ok": false, "problem": format!("EO could not write that memory entry: {}", error.0) })
        });
        if written["ok"] != json!(true) {
            return Ok(refused(
                "MEMORY_NOTE_REFUSED",
                say(text(&written, "problem")),
            ));
        }
        let entry = &written["entry"];
        let scope = scopes
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .find(|candidate| {
                candidate["scope"]["kind"] == entry["scope"]["kind"]
                    && candidate["scope"]["id"] == entry["scope"]["id"]
            });
        let kind = if text(&entry["scope"], "kind") == "project" {
            "Project"
        } else {
            "Workspace"
        };
        let scope_id = text(&entry["scope"], "id");
        let name = scope
            .as_ref()
            .and_then(|scope| scope["name"].as_str())
            .unwrap_or(scope_id);
        let title = format!("{kind}: {name} (scope {scope_id})");
        let active = self.ask("activeMemoriesIn", vec![json!([entry["scope"]])])?;
        let others: Vec<Value> = active
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|other| other["id"] != entry["id"])
            .collect();
        let closest = closest_entries(text(entry, "body"), &others);
        let answer = desktop_memory_rs::port::closest_entries_answer(
            entry["id"].clone(),
            Value::Array(closest),
        )
        .map_err(Thrown)?;
        let kept = if on_record {
            ", which your organisation's record keeps"
        } else {
            ""
        };
        Ok(json!({
            "ok": true,
            "text": format!("EO noted this in the memory of {title}{kept}. Later runs on other items are given it from now on. {answer}"),
            "data": { "entryId": entry["id"], "scope": { "kind": entry["scope"]["kind"], "id": entry["scope"]["id"] } },
        }))
    }

    /// The escalation's end (invariant 9): the turn's reader let go and its process tree ended by
    /// the host, then the run written `awaiting_input` — in this one function, so a run is never
    /// parked on a person while anything of its turn is still held.
    pub(crate) async fn end_escalated_run(
        &self,
        turn: Option<&HostTurn>,
        run_id: &str,
        item_id: &str,
        thread: Option<String>,
    ) -> Outcome<()> {
        if let Some(turn) = turn
            && let Err(error) = turn.return_turn().await
        {
            eprintln!(
                "[eo] the turn of run {run_id} that escalated did not end: {}",
                error.message()
            );
        }
        if let Some((_, active)) = self
            .state
            .borrow_mut()
            .active
            .iter_mut()
            .find(|(id, _)| id == run_id)
        {
            active.stream = None;
        }
        self.update_run(
            run_id,
            json!({ "status": "awaiting_input", "endedAt": self.now(), "threadId": thread }),
        )?;
        self.announce_run(run_id, item_id, "awaiting_input");
        Ok(())
    }
}

/// The columns of a skill `skill_read` answers from (`getSkill`'s slug, body and files).
fn skill_for_read(store: &crate::core::store::Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let mut statement =
            connection.prepare_cached("SELECT slug, body, files FROM skills WHERE id = ?1")?;
        let mut rows = statement.query([id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let files: Option<String> = row.get(2)?;
        Ok(Some(json!({
            "slug": row.get::<_, String>(0)?,
            "body": row.get::<_, String>(1)?,
            "files": files.and_then(|files| serde_json::from_str::<Value>(&files).ok()).unwrap_or_else(|| json!([])),
        })))
    })
}

/// `isSafeRelativePath(path)`: relative, and never climbing out.
fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    path.split(['/', '\\'])
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// `skillReadAnswer(skill)`: the instructions, and — where it has supporting files — the folder
/// in the working directory they were written to, and their names.
pub fn skill_read_answer(skill: &Value) -> (String, Value) {
    let slug = text(skill, "slug");
    let files: Vec<String> = if is_safe_relative_path(slug) && !slug.contains('/') {
        skill["files"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|file| text(file, "path").to_owned())
            .filter(|path| is_safe_relative_path(path) && path != "SKILL.md")
            .collect()
    } else {
        Vec::new()
    };
    let directory = (!files.is_empty()).then(|| format!("{WORKTREE_SKILLS_PATH}/{slug}"));
    let body = text(skill, "body");
    let body = if crate::ported::js_trim(body).is_empty() {
        "This skill has no instructions beyond its description.".to_owned()
    } else {
        body.trim_end_matches(crate::ported::is_js_space).to_owned()
    };
    let where_ = match &directory {
        None => String::new(),
        Some(directory) => format!(
            "\n\n---\nThis skill's supporting files are in `{directory}/` in your working directory: {}. Read them as its instructions ask.",
            files
                .iter()
                .map(|file| format!("`{file}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    (
        format!("{body}{where_}"),
        json!({ "slug": slug, "directory": directory, "files": files }),
    )
}

/// `NEAR_DUPLICATE_SIMILARITY`.
const NEAR_DUPLICATE_SIMILARITY: f64 = 0.45;

/// A body's trigrams as the full-text index holds them: case folded, whitespace runs one space.
fn index_trigrams(body: &str) -> std::collections::HashSet<String> {
    let folded = crate::ported::store::fold_case(body);
    let spaced = folded
        .split(crate::ported::is_js_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let chars: Vec<char> = spaced.chars().collect();
    chars
        .windows(3)
        .map(|piece| piece.iter().collect())
        .collect()
}

/// `closestEntries(body, entries)` (EO-611): the entries above `NEAR_DUPLICATE_SIMILARITY`,
/// closest first.
pub fn closest_entries(body: &str, entries: &[Value]) -> Vec<Value> {
    let mine = index_trigrams(body);
    let mut scored: Vec<(f64, Value)> = entries
        .iter()
        .map(|entry| {
            let theirs = index_trigrams(text(entry, "body"));
            let similarity = if mine.is_empty() || theirs.is_empty() {
                0.0
            } else {
                let shared = mine.iter().filter(|piece| theirs.contains(*piece)).count();
                (2 * shared) as f64 / (mine.len() + theirs.len()) as f64
            };
            (similarity, entry.clone())
        })
        .filter(|(similarity, _)| *similarity > NEAR_DUPLICATE_SIMILARITY)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(_, entry)| entry).collect()
}

// ── The bridge as the spine's seam ──────────────────────────────────

/// The supervisor, as the bridge's handler: each write made by [`Supervisor::handle_agent_write`]
/// with the core held busy until it is answered.
struct Handler(RefCell<Weak<Supervisor>>);

impl AgentWriteHandler for Handler {
    fn handle(
        &self,
        item_id: String,
        request: Value,
        writes: Option<Vec<String>>,
    ) -> LocalFuture<Result<Value, String>> {
        let supervisor = self.0.borrow().upgrade();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return Err("the supervisor has stopped".into());
            };
            let _busy = supervisor.busy();
            Ok(supervisor
                .handle_agent_write(&item_id, &request, writes)
                .await)
        })
    }
}

/// The write bridge on the core's listener (S6), as the spine asks it for addresses.
pub struct CoreWriteBridge {
    bridge: Rc<write_bridge::WriteBridge>,
    handler: Rc<Handler>,
    user_data: PathBuf,
}

impl CoreWriteBridge {
    /// A bridge with a fresh secret, keeping files under `user_data`.
    pub fn new(user_data: PathBuf) -> Rc<Self> {
        let handler = Rc::new(Handler(RefCell::new(Weak::new())));
        Rc::new(Self {
            bridge: write_bridge::WriteBridge::new(
                Secret::random(),
                Rc::clone(&handler) as Rc<dyn AgentWriteHandler>,
            ),
            handler,
            user_data,
        })
    }

    /// Hands what arrives to `supervisor`, its staging started afresh (`moduleStaging.sweep()`).
    pub fn serve(&self, supervisor: &Rc<Supervisor>) {
        *self.handler.0.borrow_mut() = Rc::downgrade(supervisor);
        supervisor.set_write_roots(
            self.user_data.join("attachments"),
            self.user_data.join("module-staging"),
        );
    }

    /// The listener, closed.
    pub async fn close(&self, timers: &dyn crate::core::timers::Timers) {
        self.bridge.close(timers).await;
    }
}

impl WriteBridge for CoreWriteBridge {
    fn address_for(&self, item_id: &str) -> LocalFuture<Value> {
        let (bridge, item_id) = (Rc::clone(&self.bridge), item_id.to_owned());
        Box::pin(async move { bridge.token_for(&item_id, None).await })
    }

    fn address_for_writes(&self, item_id: &str, writes: &[&str]) -> LocalFuture<Value> {
        let (bridge, item_id) = (Rc::clone(&self.bridge), item_id.to_owned());
        let writes: Vec<String> = writes.iter().map(|tool| (*tool).to_owned()).collect();
        Box::pin(async move { bridge.token_for(&item_id, Some(&writes)).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_is_read_with_its_supporting_files() {
        let (said, data) = skill_read_answer(&json!({
            "slug": "deploy",
            "body": "Run it.\n\n",
            "files": [{ "path": "check.sh", "content": "x" }, { "path": "../escape", "content": "y" }],
        }));
        assert_eq!(
            said,
            "Run it.\n\n---\nThis skill's supporting files are in `.agent/skills/deploy/` in your working directory: `check.sh`. Read them as its instructions ask."
        );
        assert_eq!(
            data,
            json!({ "slug": "deploy", "directory": ".agent/skills/deploy", "files": ["check.sh"] })
        );
        let (said, data) = skill_read_answer(&json!({ "slug": "s", "body": " ", "files": [] }));
        assert_eq!(
            said,
            "This skill has no instructions beyond its description."
        );
        assert_eq!(data["directory"], Value::Null);
    }

    #[test]
    fn the_closest_entries_are_those_that_say_nearly_the_same() {
        let entries = vec![
            json!({ "id": "a", "body": "Run pnpm install first in a fresh worktree." }),
            json!({ "id": "b", "body": "The reviewer reads the diff." }),
        ];
        let closest = closest_entries("run pnpm install first in a fresh worktree", &entries);
        assert_eq!(closest, vec![entries[0].clone()]);
    }
}
