//! The memory consolidator (rust/W7D.md, S10c): `memory/consolidator.ts`, the scheduling half of
//! automatic memory consolidation (EO-480, ARCHITECTURE.md, "What an agent is given"), on the
//! supervisor.
//!
//! It looks at every scope that holds memory, queues the due ones (`consolidationDue`,
//! `containerDoneDue`), and works the queue one consolidation at a time: `memory_consolidate` side
//! calls on the system agent's backend, model and reasoning effort (EO-578), made on their own —
//! no `insideRunId` — so each takes a global slot through S10a's side caller and `Slots`, and holds
//! it while it runs (invariant 10). Nothing here is on a dispatch's path. It never takes the slot
//! from pipeline work (EO-577): a consolidation, a batch of one and a call of one start only while
//! the pipeline is idle, and a call about to take the slot gives way. A scope that keeps failing
//! backs off, and the third failure in a row is said in a message.
//!
//! What it is given and how its answers are held is `core::memory`'s (`consolidation`,
//! `consolidation_prompts`, `consolidation_answers`, `duplicates`) and `desktop-memory-rs`'s
//! batching; what it reads and writes is `core::repo::consolidations`. Its look comes round on
//! the core's clock, every minute, and soon after a delivery or a lease let go.
//!
//! The skills it proposes after a consolidation (EO-575) are the core's own since S10d: the
//! skills the proposal call may improve (`existingSkills`), what a person discarded and the
//! applying of its answer (W7c's `memory::skill_proposals`) read and write the core's skills
//! repository (`repo::skills`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};

use super::run_supervisor::{Supervisor, opt_text, text};
use super::side_call::SideCallRequest;
use super::side_call_slots::AbortController;
use crate::core::bus::{Announcement, Kind};
use crate::core::memory::answers::AnswerSchema;
use crate::core::memory::{
    consolidation, consolidation_answers as answers, consolidation_prompts as prompts,
    container_scope, duplicates,
};
use crate::core::repo::consolidations as repo;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::{Deps, Unported};

/// `DEFAULT_INTERVAL_MS`: how often every scope is looked at.
const INTERVAL_MS: u64 = 60_000;
/// `REPOSITORY_FILE_MAX_CHARS`.
const REPOSITORY_FILE_MAX_CHARS: usize = 30_000;
const REPOSITORY_FILE_NAMES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];
// recorded-literal: MEMORY_CONSOLIDATION_INTERVAL_MS from @eo/core
const MEMORY_CONSOLIDATION_INTERVAL_MS: i64 = 86_400_000;
/// `SEQUENCE_KEPT_MS`: how long an unfinished manual sequence is taken up where it stopped.
const SEQUENCE_KEPT_MS: i64 = 2 * MEMORY_CONSOLIDATION_INTERVAL_MS;
// recorded-literal: MEMORY_CONSOLIDATE_TIMEOUT_MS from @eo/core
const MEMORY_CONSOLIDATE_TIMEOUT_MS: u64 = 180_000;
// recorded-literal: MEMORY_CONSOLIDATE_MAX_OUTPUT_TOKENS from @eo/core
const MEMORY_CONSOLIDATE_MAX_OUTPUT_TOKENS: f64 = 24_000.0;
/// `CONSOLIDATION_BATCH_LIMITS`.
const BATCH_MAX_ENTRIES: usize = duplicates::BATCH_MAX_ENTRIES;
const BATCH_MAX_CHARS: usize = duplicates::BATCH_MAX_CHARS;
/// `NEW_ENTRY_NEIGHBOURS`.
const NEW_ENTRY_NEIGHBOURS: usize = 8;
// recorded-literal: LOCAL_PERSON_ID from @eo/core
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `CONSOLIDATION_STUCK_SOURCE`.
pub const CONSOLIDATION_STUCK_SOURCE: &str = "consolidation_stuck";

const PAUSED_NOTE: &str = "EO was paused while this consolidation ran, so it was stopped and changed nothing. It is asked again once EO is resumed.";
const PAUSED_BETWEEN_NOTE: &str = "EO was paused before this batch of the consolidation started, so it changed nothing; the batches before it stay applied. It is asked again once EO is resumed.";
const DEFERRED_NOTE: &str = "Pipeline work was waiting for the global slot when this part of the consolidation was to start, so it gave way and changed nothing; anything before it stays applied. It is taken up again once nothing is waiting to be dispatched and no run is going.";
const NO_SYSTEM_AGENT_NOTE: &str = "There is no enabled system agent, whose backend consolidation runs on, so nothing was changed.";
const MOVED_NOTE: &str = "This project was moved to your organisation's record while it ran, so nothing was changed here. The record consolidates its memory now.";
const SKILLS_GAVE_WAY: &str = "Pipeline work was waiting when skills were to be proposed from this scope, so none were and the work went first; the next consolidation asks again.";

/// `containerReopenedNote(label, afterEarlierBatches)`.
fn container_reopened_note(label: &str, after_earlier_batches: bool) -> String {
    format!(
        "Work under {label} is no longer finished — an item under it was reopened, or a new one filed — so nothing was changed{}. Its memory stays in use, and ends once every item under it is finished again.",
        if after_earlier_batches {
            " by this batch; the batches before it stay applied"
        } else {
            ""
        }
    )
}

/// `keyOf(scope)`.
fn key_of(scope: &Value) -> String {
    format!("{}:{}", text(scope, "kind"), text(scope, "id"))
}

fn ids_of(entries: &[Value]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| text(entry, "id").to_owned())
        .collect()
}

fn chars_of(entries: &[Value]) -> usize {
    entries
        .iter()
        .map(|entry| crate::core::memory::js::length(text(entry, "body")))
        .sum()
}

/// What a scope is called in a consolidation's input, and the project its cost is recorded
/// against (`scopeFacts`).
#[derive(Clone)]
struct Facts {
    label: String,
    project_id: Option<String>,
}

/// One scope waiting, or being worked.
struct Queued {
    key: String,
    scope: Value,
    trigger: String,
}

/// A scope part-way through being consolidated in batches (EO-574): what its batches had, what
/// they folded (EO-575), how many succeeded and when the last did. In memory only.
struct Sequence {
    trigger: String,
    done: HashSet<String>,
    folded: Vec<String>,
    batches: usize,
    at: i64,
}

/// What a consolidation's side call came back as (`sideCallOf`).
enum Called {
    /// `NO_SYSTEM_AGENT`: no call was made.
    NoSystemAgent,
    /// `GAVE_WAY`: pipeline work was waiting for the slot it would have taken.
    GaveWay,
    /// The side call's result, `{ ok, value }` or `{ ok: false, reason, message }`.
    Answered(Value),
}

/// What one consolidation call is asked (`ConsolidationCall`).
struct Ask {
    schema: AnswerSchema,
    system: String,
    input: String,
    project_id: Option<String>,
}

#[derive(Default)]
struct State {
    /// Due scopes, in the order they became due; one per scope.
    queue: Vec<Queued>,
    sequences: HashMap<String, Sequence>,
    /// Whether the queue is being worked.
    draining: bool,
    running_key: Option<String>,
    /// The running consolidation's way to stop its side call (`abortRunning`), with the row it
    /// is for.
    current: Option<(String, AbortController)>,
    stopped: bool,
    /// Bumped by `stop`, so the interval of an older `start` ends.
    generation: u64,
    soon: bool,
    subscribed: bool,
}

/// `createMemoryConsolidator(options)`, on the supervisor.
pub struct Consolidator {
    me: Weak<Consolidator>,
    supervisor: Weak<Supervisor>,
    state: RefCell<State>,
}

/// The consolidation's own answers to what W7c's `consolidationDue` asks of its callbacks.
struct Due<'a> {
    supervisor: &'a Supervisor,
    scope: &'a Value,
}

impl Unported for Due<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        let store = &self.supervisor.store;
        match function {
            "runsDeliveredSince" => store
                .read(|c| {
                    repo::runs_delivered_from_scope_since(
                        c,
                        self.scope,
                        args.first().unwrap_or(&Value::Null),
                    )
                })
                .map(Value::from),
            "newEntries" => store
                .read(|c| repo::entries_new_since_consolidated(c, self.scope))
                .map(|ids| Value::from(ids.len())),
            other => self.supervisor.ask(other, args),
        }
    }
}

impl Consolidator {
    pub fn new(supervisor: Weak<Supervisor>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            supervisor,
            state: RefCell::new(State {
                stopped: true,
                ..State::default()
            }),
        })
    }

    fn this(&self) -> Rc<Self> {
        self.me
            .upgrade()
            .unwrap_or_else(|| unreachable!("the consolidator is only reached while it is held"))
    }

    fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.upgrade()
    }

    fn stopped(&self) -> bool {
        self.state.borrow().stopped
    }

    // ── The options `runSupervisor.ts` hands it ──

    /// `canStart`: not while the engine is paused, stopped or shutting down.
    fn can_start(s: &Supervisor) -> bool {
        let state = s.state.borrow();
        !state.paused && !state.stopped && !state.shutting_down
    }

    /// `pipelineBusy`: a run in flight, or an item nothing holds but a slot (EO-577); a question
    /// that cannot be answered is "yes", so consolidation waits rather than takes the slot.
    fn pipeline_busy(s: &Supervisor) -> bool {
        let busy = s
            .slots
            .slots_of_runs(&s.store)
            .and_then(|runs| Ok(runs > 0 || s.has_dispatchable_item()?));
        busy.unwrap_or_else(|error| {
            eprintln!(
                "[eo] whether the pipeline is idle could not be read, so memory consolidation waits: {error}"
            );
            true
        })
    }

    /// `onPendingChanged`: `memory:changed`, what the Memory section's history and its
    /// Consolidate now button are drawn from (EO-589).
    fn pending_changed(s: &Supervisor, scope: &Value) {
        s.store.push(
            "memory:changed",
            json!({ "scope": { "kind": scope["kind"], "id": scope["id"] } }),
        );
    }

    /// `heldElsewhere(projectId)`: a project the organisation's record holds, seen from a desktop.
    fn held_elsewhere(s: &Supervisor, project_id: &str) -> bool {
        s.options.runs_where != "server"
            && s.store
                .read(|c| {
                    crate::core::record::record_role::project_moved_to_the_record(c, project_id)
                })
                .unwrap_or(false)
    }

    /// `systemAgentSetup(db)`: the first enabled system agent's backend, model and reasoning
    /// effort, with its consolidation override laid over the last two (EO-578).
    fn system_agent(s: &Supervisor) -> Outcome<Option<(String, Value)>> {
        let agents = s.store.read(crate::core::repo::agents::list_agents)?;
        let Some(agent) = agents.into_iter().find(|agent| {
            text(agent, "role") == "system"
                && agent["enabled"] == json!(true)
                && agent.get("archivedAt").is_none_or(Value::is_null)
        }) else {
            return Ok(None);
        };
        let provider = text(&agent, "provider");
        let field = |config: &Value, key: &str| {
            config
                .get(key)
                .and_then(Value::as_str)
                .map(|value| crate::ported::js_trim(value).to_owned())
                .filter(|value| !value.is_empty())
        };
        let config = &agent["config"];
        // `agentReasoningEffort(agent)`: Claude's `effort`, Codex's `reasoningEffort`.
        let own_effort = match provider {
            "claude" => field(config, "effort"),
            "codex" => field(config, "reasoningEffort"),
            _ => None,
        };
        let model = field(config, "consolidationModel")
            .map(Value::String)
            .unwrap_or_else(|| agent["model"].clone());
        let effort = field(config, "consolidationReasoningEffort")
            .or(own_effort)
            .map_or(Value::Null, Value::String);
        Ok(Some((
            provider.to_owned(),
            json!({ "model": model, "reasoningEffort": effort }),
        )))
    }

    // ── What it reads ──

    fn agent_entries(s: &Supervisor, scope: &Value) -> Outcome<Vec<Value>> {
        let entries = s
            .store
            .read(|c| crate::core::repo::memories::active_memories_in(c, &json!([scope])))?;
        Ok(entries
            .into_iter()
            .filter(|entry| entry["source"]["type"] != "person")
            .collect())
    }

    fn tally_of(s: &Supervisor, scope: &Value) -> Outcome<Option<Value>> {
        let key = key_of(scope);
        Ok(s.store
            .read(repo::scope_tallies)?
            .into_iter()
            .find(|tally| key_of(&tally["scope"]) == key))
    }

    fn get_project(s: &Supervisor, id: &str) -> Outcome<Option<Value>> {
        s.store
            .read(|c| crate::core::repo::projects::get_project(c, id))
    }

    /// `scopeFacts(db, scope, workspacesElsewhere)`.
    fn scope_facts(s: &Supervisor, scope: &Value) -> Outcome<Option<Facts>> {
        let id = text(scope, "id");
        match text(scope, "kind") {
            "project" => Ok(Self::get_project(s, id)?.map(|project| Facts {
                label: format!("the project \"{}\"", text(&project, "name")),
                project_id: opt_text(&project, "id").map(str::to_owned),
            })),
            "container" => {
                let (answers, store) = s.deps();
                let container =
                    container_scope::container_of_scope(Deps::new(store, &answers), id)?;
                if container.is_null() || container["projectId"].is_null() {
                    return Ok(None);
                }
                Ok(Some(Facts {
                    label: format!(
                        "the container {} {}",
                        text(&container, "key"),
                        crate::core::memory::js::stringify(&container["title"])
                    ),
                    project_id: opt_text(&container, "projectId").map(str::to_owned),
                }))
            }
            _ => {
                if let Some(workspace) = s
                    .store
                    .read(|c| crate::core::repo::projects::get_workspace(c, id))?
                {
                    return Ok(Some(Facts {
                        label: format!(
                            "the workspace \"{}\"",
                            crate::core::repo::projects::workspace_label(&workspace)
                        ),
                        project_id: opt_text(&workspace, "projectId").map(str::to_owned),
                    }));
                }
                if s.options.runs_where != "server" {
                    return Ok(None);
                }
                let project_id = s
                    .store
                    .read(|c| crate::core::repo::memories::memory_scope_project_id(c, scope))?;
                let project = match project_id {
                    Some(project_id) => Self::get_project(s, &project_id)?,
                    None => None,
                };
                Ok(project.map(|project| Facts {
                    label: format!("a workspace of the project \"{}\"", text(&project, "name")),
                    project_id: opt_text(&project, "id").map(str::to_owned),
                }))
            }
        }
    }

    /// `heldElsewhereNow(scope)`.
    fn held_elsewhere_now(s: &Supervisor, scope: &Value) -> bool {
        match Self::scope_facts(s, scope) {
            Ok(Some(Facts {
                project_id: Some(project_id),
                ..
            })) => Self::held_elsewhere(s, &project_id),
            _ => false,
        }
    }

    /// The folder a workspace keeps on disk, where it has one.
    fn workspace_folder(s: &Supervisor, workspace_id: &str) -> Option<String> {
        let workspace = s
            .store
            .read(|c| crate::core::repo::projects::get_workspace(c, workspace_id))
            .ok()??;
        let key = match text(&workspace, "kind") {
            "git-worktree" => "repoPath",
            "folder" => "path",
            _ => return None,
        };
        workspace["config"][key].as_str().map(str::to_owned)
    }

    /// The CLAUDE.md and AGENTS.md at a folder's root, each cut to `max_chars`.
    fn files_in(folder: Option<&str>, max_chars: usize) -> Vec<Value> {
        let Some(folder) = folder.filter(|folder| !folder.is_empty()) else {
            return Vec::new();
        };
        REPOSITORY_FILE_NAMES
            .iter()
            .filter_map(|name| {
                let bytes = std::fs::read(std::path::Path::new(folder).join(name)).ok()?;
                let text = String::from_utf8_lossy(&bytes);
                let units: Vec<u16> = text.encode_utf16().collect();
                Some(json!({
                    "name": name,
                    "text": String::from_utf16_lossy(&units[..units.len().min(max_chars)]),
                    "truncated": units.len() > max_chars,
                }))
            })
            .collect()
    }

    /// `readRepositoryFiles(db, scope)`: a workspace's own files; a project's (and a container's,
    /// its project's) those of each of its workspaces, sharing one workspace's room.
    fn repository_files(s: &Supervisor, scope: &Value) -> Outcome<Vec<Value>> {
        if text(scope, "kind") == "workspace" {
            return Ok(Self::files_in(
                Self::workspace_folder(s, text(scope, "id")).as_deref(),
                REPOSITORY_FILE_MAX_CHARS,
            ));
        }
        let project_id = if text(scope, "kind") == "container" {
            s.store
                .read(|c| crate::core::repo::memories::memory_scope_project_id(c, scope))?
        } else {
            Some(text(scope, "id").to_owned())
        };
        let Some(project_id) = project_id else {
            return Ok(Vec::new());
        };
        let workspaces: Vec<(String, String)> = s
            .store
            .read(|c| crate::core::repo::projects::project_workspace_list(c, &project_id))?
            .iter()
            .filter_map(|workspace| {
                Self::workspace_folder(s, text(workspace, "id")).map(|folder| {
                    (
                        crate::core::repo::projects::workspace_label(workspace),
                        folder,
                    )
                })
            })
            .collect();
        if workspaces.is_empty() {
            return Ok(Vec::new());
        }
        let share = REPOSITORY_FILE_MAX_CHARS / workspaces.len();
        Ok(workspaces
            .iter()
            .flat_map(|(label, folder)| {
                Self::files_in(Some(folder), share)
                    .into_iter()
                    .map(move |mut file| {
                        file["workspace"] = json!(label);
                        file
                    })
            })
            .collect())
    }

    /// `neighboursOf(scope, entries, among, limit)`: the full-text index's neighbours, or `None`
    /// where it cannot be asked — then batches go by age.
    fn neighbours_of(
        s: &Supervisor,
        entries: &[Value],
        among: &[Value],
        limit: usize,
    ) -> Option<Vec<(String, Vec<String>)>> {
        s.store
            .read(|c| repo::similar_memory_neighbours(c, entries, limit, among))
            .map_err(|error| {
                eprintln!("[eo] memory entries were batched by age, not likeness: {error}");
            })
            .ok()
    }

    // ── check, pending, requestNow, poke ──

    fn queued(&self, key: &str) -> bool {
        self.state
            .borrow()
            .queue
            .iter()
            .any(|queued| queued.key == key)
    }

    fn enqueue(s: &Supervisor, state: &RefCell<State>, scope: &Value, trigger: &str) {
        state.borrow_mut().queue.push(Queued {
            key: key_of(scope),
            scope: json!({ "kind": scope["kind"], "id": scope["id"] }),
            trigger: trigger.to_owned(),
        });
        Self::pending_changed(s, scope);
    }

    /// `check()`: looks at every scope and queues the due ones.
    fn check(&self, s: &Supervisor) -> Outcome<()> {
        let at = s.now();
        for tally in s.store.read(repo::scope_tallies)? {
            let scope = &tally["scope"];
            if self.queued(&key_of(scope)) {
                continue;
            }
            let Some(facts) = Self::scope_facts(s, scope)? else {
                continue;
            };
            if facts
                .project_id
                .as_deref()
                .is_some_and(|project| Self::held_elsewhere(s, project))
            {
                continue;
            }
            let state = s.store.read(|c| repo::consolidation_state(c, scope))?;
            if text(scope, "kind") == "container" {
                let (answers, store) = s.deps();
                let finished = container_scope::container_work_finished_at(
                    Deps::new(store, &answers),
                    text(scope, "id"),
                )?;
                let restored = s
                    .store
                    .read(|c| repo::last_restored_at(c, scope, "container_done"))?;
                if consolidation::container_done_due(&json!({
                    "tally": tally,
                    "state": state,
                    "finishedAt": finished,
                    "restoredAt": restored,
                    "now": at,
                })) {
                    Self::enqueue(s, &self.state, scope, "container_done");
                    continue;
                }
            }
            let due = Due {
                supervisor: s,
                scope,
            };
            let decision = consolidation::consolidation_due(
                Deps::new(&s.store, &due),
                &json!({ "tally": tally, "state": state, "now": at }),
            )?;
            if text(&decision, "kind") == "consolidate" {
                Self::enqueue(s, &self.state, scope, text(&decision, "trigger"));
            }
        }
        Ok(())
    }

    /// `pending(scope)`: whether a consolidation of the scope is queued or running here now.
    pub fn pending(&self, scope: &Value) -> Value {
        let key = key_of(scope);
        let state = self.state.borrow();
        if state.running_key.as_deref() == Some(key.as_str()) {
            json!("running")
        } else if state.queue.iter().any(|queued| queued.key == key) {
            json!("queued")
        } else {
            Value::Null
        }
    }

    /// `requestNow(scope)` (EO-589): a person asking for one scope to be consolidated now.
    pub fn request_now(&self, scope: &Value) -> Value {
        let refused = |reason: &str, message: String| json!({ "outcome": "refused", "reason": reason, "message": message });
        let Some(s) = self.supervisor() else {
            return refused(
                "unavailable",
                "EO is stopping, so no consolidation was queued.".into(),
            );
        };
        let key = key_of(scope);
        if self.stopped() {
            return refused(
                "unavailable",
                "EO is stopping, so no consolidation was queued.".into(),
            );
        }
        let facts = match Self::scope_facts(&s, scope) {
            Ok(facts) => facts,
            Err(error) => {
                s.warn("a consolidation could not be asked for", &error);
                None
            }
        };
        let Some(facts) = facts else {
            return refused(
                "unknown_scope",
                format!(
                    "No {} has the id \"{}\", so there is nothing to consolidate.",
                    text(scope, "kind"),
                    text(scope, "id")
                ),
            );
        };
        let label = facts.label;
        let mut first = label.chars();
        let capitalised = first
            .next()
            .map(|c| c.to_uppercase().collect::<String>() + first.as_str())
            .unwrap_or_default();
        if Self::held_elsewhere_now(&s, scope) {
            return refused(
                "held_by_record",
                format!(
                    "{capitalised} is of a project your organisation's record holds. The record consolidates its memory, and this desktop leaves it alone."
                ),
            );
        }
        if !Self::can_start(&s) {
            return refused(
                "paused",
                "EO is paused, and no consolidation starts while it is, so none was queued. Resume EO and ask again.".into(),
            );
        }
        if self.queued(&key) {
            let state = if self.state.borrow().running_key.as_deref() == Some(key.as_str()) {
                "running"
            } else {
                "queued"
            };
            return json!({ "outcome": "already", "state": state, "message": format!("A consolidation of {label} is already {state}, so nothing was added.") });
        }
        if Self::agent_entries(&s, scope).map_or(true, |entries| entries.is_empty()) {
            return refused(
                "no_agent_entries",
                format!(
                    "{capitalised} holds no active entry an agent wrote, so there is nothing to consolidate: a person's entries are never consolidated."
                ),
            );
        }
        Self::enqueue(&s, &self.state, scope, "manual");
        // Started here and now if nothing is ahead of it and the pipeline is idle.
        self.drain();
        if self.state.borrow().running_key.as_deref() == Some(key.as_str()) {
            return json!({ "outcome": "started", "message": format!("Consolidation of {label} has started.") });
        }
        if Self::pipeline_busy(&s) || !self.state.borrow().draining {
            return json!({ "outcome": "queued", "behind": "pipeline", "message": format!("Consolidation of {label} is queued behind pipeline work. It starts once nothing is waiting to be dispatched and no run is going.") });
        }
        json!({ "outcome": "queued", "behind": "consolidation", "message": format!("Consolidation of {label} is queued behind another consolidation, since they run one at a time. It starts when the one before it ends.") })
    }

    /// `poke()`: a look soon, off the caller's path, and coalesced. The door for anything that may
    /// have freed the pipeline or made a scope due — a lease let go, memory delivered, a quiet chat's
    /// review ended (S10b: `supervisor.consolidator.poke()`).
    pub fn poke(&self) {
        {
            let mut state = self.state.borrow_mut();
            if state.stopped || state.soon {
                return;
            }
            state.soon = true;
        }
        let Some(s) = self.supervisor() else {
            return;
        };
        let me = self.this();
        let timers = Arc::clone(&s.timers);
        tokio::task::spawn_local(async move {
            timers.sleep(0).await;
            me.state.borrow_mut().soon = false;
            me.look();
        });
    }

    /// `look()`: check, then work the queue.
    fn look(&self) {
        if self.stopped() {
            return;
        }
        let Some(s) = self.supervisor() else {
            return;
        };
        if let Err(error) = self.check(&s) {
            s.warn("memory was not checked for consolidation", &error);
            return;
        }
        self.drain();
    }

    /// `mayWork()`: something queued, EO going and not paused, and the pipeline idle.
    fn may_work(&self, s: &Supervisor) -> bool {
        {
            let state = self.state.borrow();
            if state.stopped || state.queue.is_empty() {
                return false;
            }
        }
        Self::can_start(s) && !Self::pipeline_busy(s)
    }

    /// The next of the queue taken up: running, and said so.
    fn take_next(&self, s: &Supervisor) -> (String, Value, String) {
        let (key, scope, trigger) = {
            let mut state = self.state.borrow_mut();
            let first = &state.queue[0];
            let taken = (
                first.key.clone(),
                first.scope.clone(),
                first.trigger.clone(),
            );
            state.running_key = Some(taken.0.clone());
            taken
        };
        Self::pending_changed(s, &scope);
        (key, scope, trigger)
    }

    /// `drain()`: works the queue, one at a time, for as long as it may.
    fn drain(&self) {
        let Some(s) = self.supervisor() else {
            return;
        };
        if self.state.borrow().draining || !self.may_work(&s) {
            return;
        }
        self.state.borrow_mut().draining = true;
        let first = self.take_next(&s);
        let me = self.this();
        tokio::task::spawn_local(async move {
            let mut next = first;
            loop {
                let (key, scope, trigger) = next;
                me.consolidate(&s, &scope, &trigger).await;
                {
                    let mut state = me.state.borrow_mut();
                    state.queue.retain(|queued| queued.key != key);
                    state.running_key = None;
                }
                Self::pending_changed(&s, &scope);
                me.notice_if_stuck(&s, &scope).await;
                // Looked at again at once: a container's work may have finished while it ran.
                if !me.stopped()
                    && let Err(error) = me.check(&s)
                {
                    s.warn("memory was not checked for consolidation", &error);
                }
                if !me.may_work(&s) {
                    break;
                }
                next = me.take_next(&s);
            }
            me.state.borrow_mut().draining = false;
        });
    }

    // ── start, stop, abortRunning ──

    /// `start()`: closes what a stopped process left running, looks once, and keeps looking.
    pub fn start(&self) {
        let generation = {
            let mut state = self.state.borrow_mut();
            if !state.stopped {
                return;
            }
            state.stopped = false;
            state.generation += 1;
            state.generation
        };
        let Some(s) = self.supervisor() else {
            return;
        };
        let now = s.now();
        if let Err(error) = s
            .store
            .write(|c| repo::close_abandoned_consolidations(c, now))
        {
            s.warn(
                "unfinished memory consolidations could not be closed",
                &error,
            );
        }
        let me = self.this();
        let timers = Arc::clone(&s.timers);
        tokio::task::spawn_local(async move {
            loop {
                timers.sleep(INTERVAL_MS).await;
                {
                    let state = me.state.borrow();
                    if state.generation != generation || state.stopped {
                        return;
                    }
                }
                me.look();
            }
        });
        self.subscribe(&s);
        self.look();
    }

    /// An item filed under a container moved (EO-596): it may have been the last to finish.
    fn subscribe(&self, s: &Supervisor) {
        if std::mem::replace(&mut self.state.borrow_mut().subscribed, true) {
            return;
        }
        let Some(core) = s.core.upgrade() else {
            return;
        };
        let me = self.me.clone();
        let _ = core
            .bus
            .subscribe(Kind::TransitionApplied, move |announcement| {
                let (Some(me), Announcement::TransitionApplied { transition }) =
                    (me.upgrade(), announcement)
                else {
                    return Ok(());
                };
                if me.stopped() {
                    return Ok(());
                }
                let Some(s) = me.supervisor() else {
                    return Ok(());
                };
                match me.container_of_moved(&s, text(transition, "itemId")) {
                    Ok(true) => me.poke(),
                    Ok(false) => {}
                    Err(error) => {
                        s.warn("a move was not looked at for memory consolidation", &error);
                    }
                }
                Ok(())
            });
    }

    /// `containerOfMoved(itemId)`.
    fn container_of_moved(&self, s: &Supervisor, item_id: &str) -> Outcome<bool> {
        let Some(item) = s.get_item(item_id)? else {
            return Ok(false);
        };
        let Some(parent) = opt_text(&item, "parentId") else {
            return Ok(false);
        };
        let (answers, store) = s.deps();
        Ok(!container_scope::container_of_scope(Deps::new(store, &answers), parent)?.is_null())
    }

    /// `stop()`.
    pub fn stop(&self) {
        let mut state = self.state.borrow_mut();
        state.stopped = true;
        state.generation += 1;
        state.soon = false;
        state.queue.clear();
    }

    /// `abortRunning()`: the running consolidation stopped, its slot given back (EO-514).
    pub fn abort_running(&self) {
        let current = self.state.borrow().current.clone();
        if let Some((_, current)) = current {
            current.abort();
        }
    }

    // ── A consolidation ──

    fn fail(s: &Supervisor, row_id: &str, reason: &str, note: &str) {
        let now = s.now();
        if let Err(error) = s
            .store
            .write(|c| repo::fail_consolidation(c, row_id, reason, note, now))
        {
            s.warn(
                "a memory consolidation's failure could not be recorded",
                &error,
            );
        }
    }

    /// `mayContinue(scope, trigger, readAt)`: whether the next call of a sequence runs.
    fn may_continue(&self, s: &Supervisor, scope: &Value, trigger: &str, read_at: i64) -> bool {
        if self.stopped() || Self::held_elsewhere_now(s, scope) {
            return false;
        }
        let stopped_by = if !Self::can_start(s) {
            Some((
                consolidation::CONSOLIDATION_PAUSED_REASON,
                PAUSED_BETWEEN_NOTE,
            ))
        } else if Self::pipeline_busy(s) {
            Some((consolidation::CONSOLIDATION_DEFERRED_REASON, DEFERRED_NOTE))
        } else {
            None
        };
        let Some((reason, note)) = stopped_by else {
            return true;
        };
        let id = s.store.new_id();
        match s
            .store
            .write(|c| repo::start_consolidation(c, scope, trigger, read_at, &id))
        {
            Ok(_) => Self::fail(s, &id, reason, note),
            Err(error) => s.warn("a memory consolidation could not be recorded", &error),
        }
        false
    }

    /// The row a consolidation runs on, started when its run read its entries.
    fn start_row(
        &self,
        s: &Supervisor,
        scope: &Value,
        trigger: &str,
        read_at: i64,
    ) -> Outcome<(String, AbortController)> {
        let id = s.store.new_id();
        s.store
            .write(|c| repo::start_consolidation(c, scope, trigger, read_at, &id))?;
        let controller = AbortController::new();
        self.state.borrow_mut().current = Some((id.clone(), controller.clone()));
        Ok((id, controller))
    }

    /// `onRow`'s ending: a throw recorded as the row's failure, and the controller let go.
    fn end_row<T>(&self, s: &Supervisor, row_id: &str, result: Outcome<Option<T>>) -> Option<T> {
        self.let_go(row_id);
        match result {
            Ok(done) => done,
            Err(Thrown(message)) => {
                Self::fail(s, row_id, "error", &message);
                None
            }
        }
    }

    /// `sideCallOf(rowId, controller, request)`: one call on the system agent's backend, model and
    /// effort, held to its time and output cap, giving way to pipeline work as it would take the
    /// slot; the time it held the slot added to the row.
    async fn side_call_of(
        &self,
        s: &Rc<Supervisor>,
        row_id: &str,
        controller: &AbortController,
        asked: Ask,
    ) -> Outcome<Called> {
        let Some((backend, model)) = Self::system_agent(s)? else {
            return Ok(Called::NoSystemAgent);
        };
        let gave_way = Rc::new(Cell::new(false));
        let mut request = SideCallRequest::new(
            "memory_consolidate",
            &backend,
            asked.schema,
            &asked.system,
            &asked.input,
            MEMORY_CONSOLIDATE_TIMEOUT_MS,
        );
        request.model = Some(model);
        request.project_id = asked.project_id;
        request.signal = Some(controller.signal());
        request.max_output_tokens = Some(MEMORY_CONSOLIDATE_MAX_OUTPUT_TOKENS);
        request.give_way = Some({
            let gave_way = Rc::clone(&gave_way);
            let weak = Rc::downgrade(s);
            Rc::new(move || {
                let busy = weak.upgrade().is_some_and(|s| Self::pipeline_busy(&s));
                gave_way.set(busy);
                busy
            })
        });
        request.on_slot_held = Some({
            let weak = Rc::downgrade(s);
            let row_id = row_id.to_owned();
            Rc::new(move |ms: i64| {
                let Some(s) = weak.upgrade() else {
                    return;
                };
                #[expect(clippy::cast_precision_loss, reason = "milliseconds held")]
                let held = ms as f64;
                if let Err(error) = s
                    .store
                    .write(|c| repo::add_consolidation_slot_time(c, &row_id, held))
                {
                    s.warn(
                        "how long a memory consolidation held its slot could not be recorded",
                        &error,
                    );
                }
            })
        });
        let answer = s.seams.side_calls.side_call(request).await;
        Ok(if gave_way.get() && answer["ok"] != json!(true) {
            Called::GaveWay
        } else {
            Called::Answered(answer)
        })
    }

    /// `ask(rowId, controller, request)`: the answer, or `None` with the row failed.
    async fn ask(
        &self,
        s: &Rc<Supervisor>,
        row_id: &str,
        controller: &AbortController,
        asked: Ask,
    ) -> Outcome<Option<Value>> {
        let answer = match self.side_call_of(s, row_id, controller, asked).await? {
            Called::GaveWay => {
                Self::fail(
                    s,
                    row_id,
                    consolidation::CONSOLIDATION_DEFERRED_REASON,
                    DEFERRED_NOTE,
                );
                return Ok(None);
            }
            Called::NoSystemAgent => {
                Self::fail(s, row_id, "error", NO_SYSTEM_AGENT_NOTE);
                return Ok(None);
            }
            Called::Answered(answer) => answer,
        };
        if controller.signal().aborted() {
            Self::fail(
                s,
                row_id,
                consolidation::CONSOLIDATION_PAUSED_REASON,
                PAUSED_NOTE,
            );
            return Ok(None);
        }
        if answer["ok"] != json!(true) {
            Self::fail(
                s,
                row_id,
                answer["reason"].as_str().unwrap_or("error"),
                answer["message"].as_str().unwrap_or_default(),
            );
            return Ok(None);
        }
        Ok(Some(answer["value"].clone()))
    }

    /// `apply(rowId, scope, sent, answer, said, writeTo)`: the answer applied as its row's
    /// consolidation (`{ ok, consolidation, written }`), or `None` with the row failed.
    fn apply(
        s: &Supervisor,
        row_id: &str,
        scope: &Value,
        sent: &[Value],
        answer: &Value,
        said: Option<String>,
        write_to: Option<&Value>,
    ) -> Outcome<Option<Value>> {
        if Self::held_elsewhere_now(s, scope) {
            Self::fail(s, row_id, "changed", MOVED_NOTE);
            return Ok(None);
        }
        let mut input = json!({
            "id": row_id,
            "sent": sent,
            "answer": { "retire": answer["retire"], "merge": answer["merge"], "rewrite": answer["rewrite"] },
            "note": said,
            "now": s.now(),
        });
        if let Some(write_to) = write_to {
            input["writeTo"] = write_to.clone();
        }
        let applied = repo::apply_consolidation(&s.store, &input)?;
        if applied["ok"] != json!(true) {
            Self::fail(
                s,
                row_id,
                "changed",
                applied["problem"].as_str().unwrap_or_default(),
            );
            return Ok(None);
        }
        Ok(Some(applied))
    }

    /// `consolidate(scope, trigger)`: a scope consolidated, start to finish. Never throws.
    async fn consolidate(&self, s: &Rc<Supervisor>, scope: &Value, trigger: &str) {
        if let Err(error) = self.consolidate_now(s, scope, trigger).await {
            s.warn("memory consolidation stopped", &error);
        }
    }

    async fn consolidate_now(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        trigger: &str,
    ) -> Outcome<()> {
        let key = key_of(scope);
        let read_at = s.now();
        let read = Self::agent_entries(s, scope)?;
        let facts = Self::scope_facts(s, scope)?;
        let Some(facts) = facts.filter(|_| !read.is_empty()) else {
            self.state.borrow_mut().sequences.remove(&key);
            return Ok(());
        };
        if Self::held_elsewhere_now(s, scope) {
            return Ok(());
        }
        if trigger == "container_done" {
            return self
                .finish_container(s, scope, &facts, read_at, &read)
                .await;
        }
        // Only what is new since the last consolidation, on the schedule; a person asking, the
        // whole scope (EO-913).
        let fresh: Option<HashSet<String>> = if trigger == "manual" {
            None
        } else {
            Some(
                s.store
                    .read(|c| repo::entries_new_since_consolidated(c, scope))?
                    .into_iter()
                    .collect(),
            )
        };
        if let Some(fresh) = &fresh
            && !read.iter().any(|entry| fresh.contains(text(entry, "id")))
        {
            self.state.borrow_mut().sequences.remove(&key);
            return Ok(());
        }
        let now = s.now();
        let resumes = {
            let state = self.state.borrow();
            let failed = s.store.read(|c| repo::consolidation_state(c, scope))?["failuresSince"]
                .as_array()
                .is_some_and(|failures| !failures.is_empty());
            trigger == "manual"
                && state.sequences.get(&key).is_some_and(|kept| {
                    kept.trigger == "manual" && now - kept.at <= SEQUENCE_KEPT_MS && failed
                })
        };
        if !resumes {
            self.state.borrow_mut().sequences.insert(
                key.clone(),
                Sequence {
                    trigger: trigger.to_owned(),
                    done: HashSet::new(),
                    folded: Vec::new(),
                    batches: 0,
                    at: s.now(),
                },
            );
        }
        let mut last: Option<Value> = None;
        let record = |applied: &Value, last: &mut Option<Value>| {
            *last = Some(applied.clone());
            let mut state = self.state.borrow_mut();
            if let Some(sequence) = state.sequences.get_mut(&key) {
                for written in applied["written"].as_array().into_iter().flatten() {
                    let from: Vec<&str> = written["from"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    if from.len() > 1
                        || from
                            .iter()
                            .any(|id| sequence.folded.iter().any(|held| held == id))
                    {
                        let id = text(written, "id").to_owned();
                        if !sequence.folded.contains(&id) {
                            sequence.folded.push(id);
                        }
                    }
                }
            }
        };

        // Word-for-word duplicates, folded before anything is asked (EO-576).
        let mut entries = read.clone();
        let sets = duplicates::exact_duplicates(&read);
        if !sets.is_empty() {
            let Some(folded) = self
                .fold_exact_duplicates(s, scope, trigger, read_at, &sets)
                .await
            else {
                return Ok(());
            };
            record(&folded, &mut last);
            let gone: Vec<&Value> = folded["consolidation"]["retiredIds"]
                .as_array()
                .map(|ids| ids.iter().collect())
                .unwrap_or_default();
            entries.retain(|entry| !gone.contains(&&entry["id"]));
            if !self.may_continue(s, scope, trigger, read_at) {
                return Ok(());
            }
        }

        let done: HashSet<String> = self
            .state
            .borrow()
            .sequences
            .get(&key)
            .map(|sequence| sequence.done.clone())
            .unwrap_or_default();
        let pending: Vec<Value> = entries
            .iter()
            .filter(|entry| !done.contains(text(entry, "id")))
            .cloned()
            .collect();
        let whole_run = pending.len() == entries.len();
        let limits = json!({ "maxEntries": BATCH_MAX_ENTRIES, "maxChars": BATCH_MAX_CHARS });
        let (plan, likely): (Vec<Vec<Value>>, Value) = match &fresh {
            Some(fresh) => {
                let new_ones: Vec<Value> = pending
                    .iter()
                    .filter(|entry| fresh.contains(text(entry, "id")))
                    .cloned()
                    .collect();
                let neighbours = if !new_ones.is_empty() && pending.len() > 1 {
                    Self::neighbours_of(s, &new_ones, &pending, NEW_ENTRY_NEIGHBOURS)
                } else {
                    None
                };
                let plan = desktop_memory_rs::port::plan_new_entry_batches(
                    Value::Array(new_ones),
                    Value::Array(pending.clone()),
                    marker(neighbours.as_ref()),
                    limits,
                )
                .map_err(Thrown)?;
                let flat: Vec<Value> = plan.iter().flatten().cloned().collect();
                let groups = duplicates::near_duplicate_groups(
                    &flat,
                    lookup(neighbours.as_ref()).as_ref(),
                    BATCH_MAX_ENTRIES,
                    BATCH_MAX_CHARS,
                );
                (plan, duplicates::likely_duplicates_of(&groups))
            }
            None => {
                let neighbours = if pending.len() > 1 {
                    Self::neighbours_of(s, &pending, &pending, BATCH_MAX_ENTRIES)
                } else {
                    None
                };
                let alike = duplicates::near_duplicate_groups(
                    &pending,
                    lookup(neighbours.as_ref()).as_ref(),
                    BATCH_MAX_ENTRIES,
                    BATCH_MAX_CHARS,
                );
                let likely = duplicates::likely_duplicates_of(&alike);
                let fits_one =
                    pending.len() <= BATCH_MAX_ENTRIES && chars_of(&pending) <= BATCH_MAX_CHARS;
                let plan = if fits_one {
                    if pending.is_empty() {
                        Vec::new()
                    } else {
                        vec![pending.clone()]
                    }
                } else {
                    desktop_memory_rs::port::plan_batches(
                        Value::Array(pending.clone()),
                        marker(neighbours.as_ref()),
                        limits,
                        json!(alike),
                    )
                    .map_err(Thrown)?
                };
                (plan, likely)
            }
        };
        let batches_before = self
            .state
            .borrow()
            .sequences
            .get(&key)
            .map_or(0, |sequence| sequence.batches);
        // A scheduled run's batches are never the whole scope, and say so.
        let batched = fresh.is_some() || plan.len() > 1 || batches_before > 0;
        let fresh_marker = fresh.as_ref().map(|fresh| {
            let mut ids: Vec<&String> = fresh.iter().collect();
            ids.sort();
            json!({ "$set": ids })
        });

        for (at, batch) in plan.iter().enumerate() {
            if at > 0 && !self.may_continue(s, scope, trigger, read_at) {
                return Ok(());
            }
            let part = batched.then(|| {
                let mut part = json!({ "index": at + 1, "count": plan.len() });
                if let Some(fresh) = &fresh_marker {
                    part["fresh"] = fresh.clone();
                }
                part
            });
            let Some(applied) = self
                .consolidate_batch(s, scope, trigger, &facts, read_at, batch, part, &likely)
                .await
            else {
                return Ok(());
            };
            record(&applied, &mut last);
            let now = s.now();
            let mut state = self.state.borrow_mut();
            if let Some(sequence) = state.sequences.get_mut(&key) {
                sequence.batches += 1;
                sequence.at = now;
                sequence.done.extend(ids_of(batch));
                for written in applied["written"].as_array().into_iter().flatten() {
                    sequence.done.insert(text(written, "id").to_owned());
                }
            }
        }

        // The cross-batch pass reads every entry's first line, so it is the whole scope's.
        let batches = self
            .state
            .borrow()
            .sequences
            .get(&key)
            .map_or(0, |sequence| sequence.batches);
        if fresh.is_none() && batches > 1 {
            if !self.may_continue(s, scope, trigger, read_at) {
                return Ok(());
            }
            match self
                .cross_batch_pass(s, scope, trigger, &facts, read_at)
                .await
            {
                None => return Ok(()),
                Some(Some(passed)) => record(&passed, &mut last),
                Some(None) => {}
            }
        }

        // `succeeded()`.
        let folded = self
            .state
            .borrow_mut()
            .sequences
            .remove(&key)
            .map(|sequence| sequence.folded)
            .unwrap_or_default();
        if let Some(last) = &last {
            let id = text(&last["consolidation"], "id").to_owned();
            if whole_run {
                s.store
                    .write(|c| repo::mark_consolidation_run_complete(c, &id))?;
            }
            if text(scope, "kind") != "container" {
                self.propose_skills(s, scope, &facts, &id, folded).await;
            }
        }
        Ok(())
    }

    /// `foldExactDuplicates(scope, trigger, readAt, sets)`: word-for-word duplicates folded as one
    /// consolidation with no side call, the newest of each kept.
    async fn fold_exact_duplicates(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        trigger: &str,
        read_at: i64,
        sets: &[Value],
    ) -> Option<Value> {
        let retired: usize = sets
            .iter()
            .map(|set| set["retired"].as_array().map_or(0, Vec::len))
            .sum();
        let one = retired == 1;
        let said = format!(
            "{retired} {} word for word {} retired without asking a model, keeping the newest of each.",
            if one {
                "entry that repeated another"
            } else {
                "entries that repeated another"
            },
            if one { "was" } else { "were" }
        );
        let (row_id, _controller) = match self.start_row(s, scope, trigger, read_at) {
            Ok(row) => row,
            Err(error) => {
                s.warn("a memory consolidation could not be started", &error);
                return None;
            }
        };
        let sent: Vec<Value> = sets
            .iter()
            .flat_map(|set| {
                std::iter::once(set["kept"].clone())
                    .chain(set["retired"].as_array().cloned().unwrap_or_default())
            })
            .collect();
        let operations = duplicates::exact_duplicate_operations(sets);
        let result = Self::apply(s, &row_id, scope, &sent, &operations, Some(said), None);
        self.end_row(s, &row_id, result)
    }

    /// `consolidateBatch(...)`: one batch — or a scope's whole set — asked and applied.
    #[expect(clippy::too_many_arguments, reason = "the TypeScript's own parameters")]
    async fn consolidate_batch(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        trigger: &str,
        facts: &Facts,
        read_at: i64,
        sent: &[Value],
        part: Option<Value>,
        likely: &Value,
    ) -> Option<Value> {
        let tally = match Self::tally_of(s, scope) {
            Ok(Some(tally)) => tally,
            Ok(None) => return None,
            Err(error) => {
                s.warn("a memory consolidation could not be started", &error);
                return None;
            }
        };
        let (row_id, controller) = match self.start_row(s, scope, trigger, read_at) {
            Ok(row) => row,
            Err(error) => {
                s.warn("a memory consolidation could not be started", &error);
                return None;
            }
        };
        let result = async {
            let files = Self::repository_files(s, scope)?;
            let mut input = json!({
                "scopeLabel": facts.label,
                "entries": sent,
                "repositoryFiles": files,
                "likelyDuplicates": likely,
                "now": s.now(),
            });
            if let Some(mut part) = part {
                part["scopeEntries"] = tally["agentEntries"].clone();
                part["scopeChars"] = tally["agentChars"].clone();
                input["batch"] = part;
            }
            let Some(answer) = self
                .ask(
                    s,
                    &row_id,
                    &controller,
                    Ask {
                        schema: answers::consolidation(sent),
                        system: prompts::consolidate_system(),
                        input: prompts::consolidation_input(&input),
                        project_id: facts.project_id.clone(),
                    },
                )
                .await?
            else {
                return Ok(None);
            };
            // Each rewrite's reason, tested against what this call was given (EO-913).
            let checked = prompts::check_rewrite_reasons(
                &answer,
                &json!({ "given": sent, "repositoryFiles": files }),
            );
            let note = prompts::dropped_rewrites_note(
                checked["dropped"].as_array().map_or(&[], Vec::as_slice),
            );
            Self::apply(s, &row_id, scope, sent, &checked["answer"], note, None)
        }
        .await;
        self.end_row(s, &row_id, result)
    }

    /// `containerStillFinished(scope)`: every item under it terminal, and no restore since.
    fn container_still_finished(s: &Supervisor, scope: &Value) -> Outcome<bool> {
        let (answers, store) = s.deps();
        let finished = container_scope::container_work_finished_at(
            Deps::new(store, &answers),
            text(scope, "id"),
        )?;
        let Some(finished) = finished.as_f64() else {
            return Ok(false);
        };
        let restored = s
            .store
            .read(|c| repo::last_restored_at(c, scope, "container_done"))?;
        #[expect(clippy::cast_precision_loss, reason = "a timestamp")]
        Ok(restored.is_none_or(|restored| (restored as f64) < finished))
    }

    /// `finishContainer(scope, facts, readAt, read)` (EO-596): a container's memory ended — what
    /// still holds written to its project, the rest retired.
    async fn finish_container(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        facts: &Facts,
        read_at: i64,
        read: &[Value],
    ) -> Outcome<()> {
        let Some(project_id) = &facts.project_id else {
            return Ok(());
        };
        let Some(project) = Self::get_project(s, project_id)? else {
            return Ok(());
        };
        let into = json!({ "kind": "project", "id": project["id"] });
        let project_name = text(&project, "name").to_owned();
        let neighbours = if read.len() > 1 {
            Self::neighbours_of(s, read, read, BATCH_MAX_ENTRIES)
        } else {
            None
        };
        let alike = duplicates::near_duplicate_groups(
            read,
            lookup(neighbours.as_ref()).as_ref(),
            BATCH_MAX_ENTRIES,
            BATCH_MAX_CHARS,
        );
        let fits_one = read.len() <= BATCH_MAX_ENTRIES && chars_of(read) <= BATCH_MAX_CHARS;
        let plan = if fits_one {
            vec![read.to_vec()]
        } else {
            desktop_memory_rs::port::plan_batches(
                Value::Array(read.to_vec()),
                marker(neighbours.as_ref()),
                json!({ "maxEntries": BATCH_MAX_ENTRIES, "maxChars": BATCH_MAX_CHARS }),
                json!(alike),
            )
            .map_err(Thrown)?
        };
        for (at, batch) in plan.iter().enumerate() {
            if at > 0 && !self.may_continue(s, scope, "container_done", read_at) {
                return Ok(());
            }
            if !Self::container_still_finished(s, scope)? {
                let note = container_reopened_note(&facts.label, at > 0);
                let now = s.now();
                let id = s.store.new_id();
                s.store.write(|c| {
                    repo::record_skipped_consolidation(c, scope, "container_done", &note, now, &id)
                })?;
                return Ok(());
            }
            let (row_id, controller) = self.start_row(s, scope, "container_done", read_at)?;
            let result = async {
                let mut input = json!({
                    "containerLabel": facts.label,
                    "projectLabel": format!("the project \"{project_name}\""),
                    "entries": batch,
                    "now": s.now(),
                });
                if plan.len() > 1 {
                    input["batch"] =
                        json!({ "index": at + 1, "count": plan.len(), "scopeEntries": read.len() });
                }
                let Some(answer) = self
                    .ask(
                        s,
                        &row_id,
                        &controller,
                        Ask {
                            schema: answers::container_done(batch),
                            system: prompts::container_done_system(),
                            input: prompts::container_done_input(&input),
                            project_id: facts.project_id.clone(),
                        },
                    )
                    .await?
                else {
                    return Ok(None);
                };
                // Work reopened while the call ran makes the answer stale.
                if !Self::container_still_finished(s, scope)? {
                    let note = container_reopened_note(&facts.label, at > 0);
                    let now = s.now();
                    s.store
                        .write(|c| repo::skip_consolidation(c, &row_id, &note, now))?;
                    return Ok(None);
                }
                let keep = answer["keep"].as_array().cloned().unwrap_or_default();
                let kept = keep.len();
                let drawn: usize = keep
                    .iter()
                    .map(|keep| keep["from"].as_array().map_or(0, Vec::len))
                    .sum();
                let retired = batch.len().saturating_sub(drawn);
                let said = format!(
                    "Every item filed under {} is finished, so its memory ended: {kept} {} kept as entries of the project \"{project_name}\", and {retired} {} only true while the work was in progress {} retired.",
                    facts.label,
                    if kept == 1 { "fact was" } else { "facts were" },
                    if retired == 1 {
                        "entry that was"
                    } else {
                        "entries that were"
                    },
                    if retired == 1 { "was" } else { "were" },
                );
                let operations = prompts::container_done_operations(batch, &answer);
                Self::apply(s, &row_id, scope, batch, &operations, Some(said), Some(&into))
            }
            .await;
            let Some(applied) = self.end_row(s, &row_id, result) else {
                return Ok(());
            };
            if at == plan.len() - 1 {
                let id = text(&applied["consolidation"], "id").to_owned();
                s.store
                    .write(|c| repo::mark_consolidation_run_complete(c, &id))?;
            }
        }
        Ok(())
    }

    /// `crossBatchPass(scope, trigger, facts, readAt)` (EO-574): duplicates that fell into
    /// different batches, as one consolidation. `Some(Some(applied))` when it succeeded,
    /// `Some(None)` when there were too few entries to ask about, `None` when it failed.
    async fn cross_batch_pass(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        trigger: &str,
        facts: &Facts,
        read_at: i64,
    ) -> Option<Option<Value>> {
        let entries = match Self::agent_entries(s, scope) {
            Ok(entries) => entries,
            Err(error) => {
                s.warn("memory consolidation stopped", &error);
                return None;
            }
        };
        if entries.len() < 2 {
            return Some(None);
        }
        let (row_id, controller) = match self.start_row(s, scope, trigger, read_at) {
            Ok(row) => row,
            Err(error) => {
                s.warn("a memory consolidation could not be started", &error);
                return None;
            }
        };
        let result = async {
            let input = desktop_memory_rs::port::merge_candidates_input(
                json!({ "scopeLabel": facts.label, "entries": entries }),
            )
            .map_err(Thrown)?;
            let Some(candidates) = self
                .ask(
                    s,
                    &row_id,
                    &controller,
                    Ask {
                        schema: answers::merge_candidates(&entries),
                        system: prompts::merge_candidates_system(),
                        input: input.as_str().unwrap_or_default().to_owned(),
                        project_id: facts.project_id.clone(),
                    },
                )
                .await?
            else {
                return Ok(None);
            };
            let groups = desktop_memory_rs::port::pick_candidate_groups(
                candidates["groups"].clone(),
                Value::Array(entries.clone()),
                json!({ "maxEntries": BATCH_MAX_ENTRIES, "maxChars": BATCH_MAX_CHARS }),
            )
            .map_err(Thrown)?;
            let nothing = json!({ "retire": [], "merge": [], "rewrite": [] });
            if groups.is_empty() {
                return Self::apply(s, &row_id, scope, &[], &nothing, None, None);
            }
            let sent: Vec<Value> = groups.iter().flatten().cloned().collect();
            let Some(answer) = self
                .ask(
                    s,
                    &row_id,
                    &controller,
                    Ask {
                        schema: answers::consolidation(&sent),
                        system: prompts::cross_batch_merge_system(),
                        input: prompts::cross_batch_merge_input(
                            &json!({ "scopeLabel": facts.label, "groups": groups, "now": s.now() }),
                        ),
                        project_id: facts.project_id.clone(),
                    },
                )
                .await?
            else {
                return Ok(None);
            };
            let checked = prompts::check_rewrite_reasons(
                &answer,
                &json!({ "given": sent, "repositoryFiles": [] }),
            );
            let note = prompts::dropped_rewrites_note(
                checked["dropped"].as_array().map_or(&[], Vec::as_slice),
            );
            Self::apply(s, &row_id, scope, &sent, &checked["answer"], note, None)
        }
        .await;
        self.end_row(s, &row_id, result).map(Some)
    }

    /// `proposeSkills(scope, facts, consolidationId, folded)` (EO-483, EO-575, EO-719): skill
    /// proposals asked for in a call of their own, and applied under the consolidation. Whatever
    /// happens here is a sentence on its note, never its failure.
    async fn propose_skills(
        &self,
        s: &Rc<Supervisor>,
        scope: &Value,
        facts: &Facts,
        consolidation_id: &str,
        folded: Vec<String>,
    ) {
        let say = |note: &str| {
            if let Err(error) = s
                .store
                .write(|c| repo::append_consolidation_note(c, consolidation_id, note))
            {
                s.warn("a memory consolidation's note could not be written", &error);
            }
        };
        if self.stopped() || Self::held_elsewhere_now(s, scope) {
            return;
        }
        if !Self::can_start(s) {
            say(
                "EO was paused before skills were proposed from this scope, so none were; the next consolidation asks again.",
            );
            return;
        }
        if Self::pipeline_busy(s) {
            say(SKILLS_GAVE_WAY);
            return;
        }
        let controller = AbortController::new();
        let tag = format!("skills:{consolidation_id}");
        self.state.borrow_mut().current = Some((tag.clone(), controller.clone()));
        let proposed = async {
            let entries = Self::agent_entries(s, scope)?;
            if entries.is_empty() {
                return Ok(());
            }
            // What an improvement's target slug means is what the call was shown (S10d: the
            // skills repository is the core's, so both facts are read here).
            let shown = s.store.read(|c| existing_skills(c, scope))?;
            let discarded = {
                let (answers, store) = s.deps();
                crate::core::memory::skill_proposals::discarded_skill_proposals(
                    Deps::new(store, &answers),
                    scope,
                )?
            };
            let source_items = entries
                .iter()
                .map(|entry| {
                    let item = (entry["source"]["type"] == "run")
                        .then(|| entry["source"]["itemId"].as_str().map(str::to_owned))
                        .flatten();
                    (text(entry, "id").to_owned(), item)
                })
                .collect();
            let input = prompts::skill_proposals_input(&json!({
                "scopeLabel": facts.label,
                "scope": scope,
                "entries": entries,
                "skills": shown,
                "discarded": discarded,
                "now": s.now(),
            }));
            let called = self
                .side_call_of(
                    s,
                    consolidation_id,
                    &controller,
                    Ask {
                        schema: answers::skill_proposals(&entries, scope, source_items),
                        system: prompts::propose_skills_system(),
                        input,
                        project_id: facts.project_id.clone(),
                    },
                )
                .await?;
            let answer = match called {
                Called::NoSystemAgent => {
                    say("Skills were not proposed: there is no enabled system agent to ask.");
                    return Ok(());
                }
                Called::GaveWay => {
                    say(SKILLS_GAVE_WAY);
                    return Ok(());
                }
                Called::Answered(answer) => answer,
            };
            if controller.signal().aborted() {
                say("EO was paused while skills were being proposed from this scope, so none were; the next consolidation asks again.");
                return Ok(());
            }
            if answer["ok"] != json!(true) {
                say(&format!(
                    "Skills were not proposed: {}",
                    answer["message"].as_str().unwrap_or_default()
                ));
                return Ok(());
            }
            let skills = answer["value"]["skills"].clone();
            if skills.as_array().is_none_or(Vec::is_empty) {
                return Ok(());
            }
            if Self::held_elsewhere_now(s, scope) {
                return Ok(());
            }
            let shown_pairs: Vec<Value> = shown
                .iter()
                .take(prompts::EXISTING_SKILLS_MAX)
                .map(|skill| json!([skill["slug"], skill["id"]]))
                .collect();
            let max_body = s.read_guards()?["skillMaxBodyChars"].clone();
            // `applySkillProposals`, natively (S10d): each proposal saved through `saveSkill`
            // with the consolidation as author, held back or refused, in one synchronous step.
            let posted = {
                let (answers, store) = s.deps();
                crate::core::memory::skill_proposals::apply_skill_proposals(
                    Deps::new(store, &answers),
                    &json!({
                        "consolidationId": consolidation_id,
                        "scope": scope,
                        "proposals": skills,
                        "folded": folded,
                        "shown": { "$map": shown_pairs },
                        "maxBodyChars": if max_body.is_number() { max_body } else { Value::Null },
                        "now": s.now(),
                    }),
                )?
            };
            let notes: Vec<&str> = posted["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !notes.is_empty() {
                say(&notes.join(" "));
            }
            Ok::<(), Thrown>(())
        }
        .await;
        if let Err(error) = proposed {
            s.warn(
                "skills were not proposed after a memory consolidation",
                &error,
            );
        }
        self.let_go(&tag);
    }

    /// `if (current === controller) current = null`.
    fn let_go(&self, tag: &str) {
        let mut state = self.state.borrow_mut();
        if state.current.as_ref().is_some_and(|(held, _)| held == tag) {
            state.current = None;
        }
    }

    /// `noticeIfStuck(scope)` (EO-577, EO-727): at the third failure in a row, a message saying
    /// the scope's consolidation is stuck, once; resolved once a later one succeeds. Never throws.
    async fn notice_if_stuck(&self, s: &Supervisor, scope: &Value) {
        let noticed: Outcome<()> = async {
            let state = s.store.read(|c| repo::consolidation_state(c, scope))?;
            if state["failuresSince"].as_array().is_none_or(Vec::is_empty) {
                let now = json!(s.now());
                crate::core::store::messages::resolve_messages_about(
                    &s.store,
                    CONSOLIDATION_STUCK_SOURCE,
                    &key_of(scope),
                    Some(&now),
                )?;
                return Ok(());
            }
            let owed = consolidation::stuck_notice_owed(&state);
            if owed.is_null() {
                return Ok(());
            }
            let facts = Self::scope_facts(s, scope)?;
            let tally = Self::tally_of(s, scope)?;
            let (Some(facts), Some(tally)) = (facts, tally) else {
                return Ok(());
            };
            if Self::held_elsewhere_now(s, scope) {
                return Ok(());
            }
            let body = consolidation::stuck_notice_body(&json!({
                "scopeLabel": facts.label,
                "tally": tally,
                "failures": consolidation::consecutive_failures(&state).len(),
                "last": owed,
                "retryAt": consolidation::retry_at(&state),
            }));
            // `ItemRecord.sendMessage`: on the organisation's record, each admin (EO-727).
            let message = json!({
                "recipientId": LOCAL_PERSON_ID,
                "projectId": facts.project_id,
                "source": CONSOLIDATION_STUCK_SOURCE,
                "subject": key_of(scope),
                "body": body,
            });
            let sent = match s.seams.record.send_message(&message) {
                Some(sending) => sending.await?,
                None => {
                    let now = json!(s.now());
                    let sent = crate::core::store::messages::send_message(&s.store, &message, Some(&now))?;
                    json!({ "ok": true, "messages": [sent] })
                }
            };
            if sent["ok"] != json!(true) {
                // Not marked: the next failure tries again.
                let note = format!(
                    "Consolidation of this scope is stuck, and the message saying so could not be sent: {}",
                    text(&sent, "problem")
                );
                s.store
                    .write(|c| repo::append_consolidation_note(c, text(&owed, "id"), &note))?;
                return Ok(());
            }
            let at = s.now();
            s.store
                .write(|c| repo::mark_consolidation_stuck_noticed(c, text(&owed, "id"), at))?;
            Ok(())
        }
        .await;
        if let Err(error) = noticed {
            s.warn(
                "that memory consolidation is stuck could not be said",
                &error,
            );
        }
    }
}

/// The neighbours as `desktop-memory-rs` reads a `Map` (`{ "$map": [[id, [ids]], …] }`), or
/// `null`.
fn marker(neighbours: Option<&Vec<(String, Vec<String>)>>) -> Value {
    neighbours.map_or(Value::Null, |neighbours| {
        json!({ "$map": neighbours.iter().map(|(id, ids)| json!([id, ids])).collect::<Vec<_>>() })
    })
}

/// The neighbours as `duplicates.rs` reads them.
fn lookup(neighbours: Option<&Vec<(String, Vec<String>)>>) -> Option<HashMap<String, Vec<String>>> {
    neighbours.map(|neighbours| neighbours.iter().cloned().collect())
}

/// `existingSkills(db, scope)`: the live skills a consolidation's proposal call may improve — the
/// global ones, and those of exactly this scope — each with where it applies.
fn existing_skills(
    connection: &rusqlite::Connection,
    scope: &Value,
) -> rusqlite::Result<Vec<Value>> {
    let kind = scope["kind"].as_str().unwrap_or_default();
    Ok(crate::core::repo::skills::list_skills(connection, false)?
        .into_iter()
        .filter_map(|skill| {
            let held = &skill["scope"];
            let label = match held["kind"].as_str() {
                Some("global") => "global".to_owned(),
                Some("project") if kind == "project" && held["projectId"] == scope["id"] => {
                    "this project".to_owned()
                }
                Some("workspace") if kind == "workspace" && held["workspaceId"] == scope["id"] => {
                    "this workspace".to_owned()
                }
                _ => return None,
            };
            Some(json!({
                "id": skill["id"],
                "slug": skill["slug"],
                "description": skill["description"],
                "scopeLabel": label,
                "body": skill["body"],
            }))
        })
        .collect())
}
