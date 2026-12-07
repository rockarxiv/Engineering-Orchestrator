//! `record/adopt.ts`: moving a project to the record (EO-325). Everything on it goes up through
//! `record:adopt`, in the schema's dependency order, the person who signed in standing where the
//! implicit local person stood; nothing here changes until every page has landed whole, and then
//! the local rows are rewritten, the runs marked synced, the project marked the record's and its
//! watches queued for it. A move that fails leaves the project exactly as it was, and asks the
//! record to take back what half arrived.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::reads;
use crate::core::channels::commands::{field, text};
use crate::core::channels::identity::people::LOCAL_PERSON_ID;
use crate::core::record::gated::run_command;
use crate::core::record::remote_record::LocalFuture;
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, run_events, runs};

/// How this machine hands a project to its record, and who it signed in as (`KeepOrMoveContext`).
pub trait Handover {
    /// `signedIn()`: whether this machine has a record to move anything to.
    fn signed_in(&self) -> bool;
    /// `personId()`: who it signed in as, `None` where it has not or the sign-in names nobody.
    fn person_id(&self) -> Option<String>;
    /// `personName()`: what the organisation calls them, where it is signed in.
    fn person_name(&self) -> Option<String>;
    /// `send(request)`: one page handed to the record (`record:adopt`), answered with what it
    /// accepted or the sentence saying why not.
    fn send(&self, request: Value) -> LocalFuture<'_, Result<Value, String>>;
    /// Whether there is a file store to read a moved file from (`files`).
    fn has_files(&self) -> bool;
    /// `files.read(path)`: a moved file's bytes, or `None` where they are gone.
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
}

/// `PAGE`: how many of each kind of row one request carries.
const PAGE_AGENTS: usize = 100;
const PAGE_ITEMS: usize = 100;
const PAGE_RUNS: usize = 50;
const PAGE_EVENTS: usize = 500;
const PAGE_TRANSITIONS: usize = 200;
const PAGE_COMMENTS: usize = 100;
const PAGE_MENTIONS: usize = 500;
const PAGE_MEMORIES: usize = 200;
const PAGE_SKILLS: usize = 100;
/// How many passes before EO gives up on the project going quiet.
const PASSES: usize = 5;

/// `RecordAdoptCountsSchema`'s lists, in its order (`sentInPage`'s).
pub const COUNTED: [&str; 18] = [
    "itemTypes",
    "pipelines",
    "steps",
    "routes",
    "agents",
    "jobs",
    "occurrences",
    "items",
    "runs",
    "runEvents",
    "transitions",
    "comments",
    "mentions",
    "deps",
    "extensions",
    "attachments",
    "memories",
    "skills",
];

/// `emptyPage()`.
pub fn empty_page() -> Map<String, Value> {
    let mut page = Map::new();
    for list in [
        "itemTypes",
        "pipelines",
        "agents",
        "jobs",
        "occurrences",
        "items",
        "runs",
        "runEvents",
        "transitions",
        "comments",
        "mentions",
        "deps",
    ] {
        page.insert(list.into(), json!([]));
    }
    page.insert("graph".into(), json!(false));
    for list in ["extensions", "attachments", "memories", "skills"] {
        page.insert(list.into(), json!([]));
    }
    page
}

/// `emptyCounts()`.
pub fn empty_counts() -> Map<String, Value> {
    let mut counts: Map<String, Value> = COUNTED
        .iter()
        .map(|list| ((*list).to_owned(), json!(0)))
        .collect();
    counts.insert("skipped".into(), json!([]));
    counts
}

fn length(page: &Map<String, Value>, list: &str) -> usize {
    page.get(list).and_then(Value::as_array).map_or(0, Vec::len)
}

fn nested(page: &Map<String, Value>, list: &str, inner: &str) -> usize {
    page.get(list)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|one| field(one, inner).as_array().map_or(0, Vec::len))
        .sum()
}

/// `sentInPage(page)`: what one page carried, counted as the record counts what it holds.
fn sent_in_page(page: &Map<String, Value>) -> Vec<(&'static str, usize)> {
    COUNTED
        .iter()
        .map(|list| {
            let count = match *list {
                "steps" => nested(page, "pipelines", "steps"),
                "routes" => nested(page, "pipelines", "routes"),
                "runEvents" => nested(page, "runEvents", "events"),
                other => length(page, other),
            };
            (*list, count)
        })
        .collect()
}

/// `shortfall(sent, accepted)`: the first list the record did not take whole.
fn shortfall(sent: &[(&str, usize)], accepted: &Value) -> Option<String> {
    sent.iter().find_map(|(what, count)| {
        let got = field(accepted, what).as_f64().unwrap_or(0.0);
        (got < *count as f64).then(|| {
            format!(
                "The record took {} of {count} {what} EO sent it, so the move is not complete.",
                crate::ported::js::number(got)
            )
        })
    })
}

fn chunks(rows: &[Value], size: usize) -> Vec<Vec<Value>> {
    rows.chunks(size).map(<[Value]>::to_vec).collect()
}

/// `SentVersions`: what has already gone up, by table, at the version it went up at.
#[derive(Default)]
struct Sent {
    agents: HashMap<String, f64>,
    items: HashMap<String, f64>,
    runs: HashMap<String, f64>,
    transitions: HashSet<String>,
    comments: HashMap<String, bool>,
    mentions: HashMap<String, String>,
    files: HashSet<String>,
    memories: HashMap<String, f64>,
    skills: HashMap<String, f64>,
    /// The dependency graph as last sent; `None` before it ever was.
    graph: Option<String>,
}

/// `stale(seen, id, version)`.
fn stale(seen: &HashMap<String, f64>, id: &str, version: &Value) -> bool {
    let version = version.as_f64().unwrap_or(f64::NAN);
    seen.get(id).is_none_or(|sent_at| version > *sent_at)
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

/// One move in progress: what `moveProjectToRecord`'s closures share.
struct Move<'a> {
    store: &'a Store,
    handover: &'a dyn Handover,
    project_id: &'a str,
    person_id: &'a str,
    /// The project as it was when the move began (`project`).
    project: Value,
    /// `total`'s `skipped`, the one running part the answer keeps.
    skipped: Vec<Value>,
    sent: Sent,
}

/// What a step of the move answers: carry on, or stop with a sentence.
type Step<T> = Outcome<Result<T, String>>;

impl Move<'_> {
    /// `asPerson(id)`.
    fn as_person(&self, id: &Value) -> Value {
        if id == LOCAL_PERSON_ID {
            json!(self.person_id)
        } else {
            id.clone()
        }
    }

    /// `wireNow()`: the project row read afresh on every request.
    fn wire_now(&self) -> Outcome<Value> {
        let current =
            project_row(self.store, self.project_id)?.unwrap_or_else(|| self.project.clone());
        Ok(json!({
            "id": field(&current, "id"),
            "name": field(&current, "name"),
            "keyPrefix": field(&current, "keyPrefix"),
            "ownerId": self.person_id,
            "managedAt": self.store.now(),
            "createdAt": field(&current, "createdAt"),
            "updatedAt": field(&current, "updatedAt"),
        }))
    }

    /// `send(part, final)`: one request, and the check that makes it mean something.
    async fn send(&mut self, part: Map<String, Value>, last: bool) -> Outcome<Option<String>> {
        let mut page = empty_page();
        for (list, rows) in part {
            page.insert(list, rows);
        }
        let key_prefix = text(field(&self.project, "keyPrefix"));
        let request = json!({
            "project": self.wire_now()?,
            "keyNextValue": self.store.read(|c| reads::key_counter_for(c, &key_prefix))?,
            "final": last,
            "abandon": false,
            "page": Value::Object(page.clone()),
        });
        let answer = self.handover.send(request).await;
        let accepted = match answer {
            Err(problem) => return Ok(Some(problem)),
            Ok(accepted) => accepted,
        };
        let skipped: Vec<Value> = field(&accepted, "skipped")
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.skipped.extend(skipped.iter().cloned());
        if !skipped.is_empty() {
            let said: Vec<String> = skipped.iter().map(text).collect();
            return Ok(Some(format!(
                "The record could not take part of this project: {}",
                said.join("; ")
            )));
        }
        Ok(shortfall(&sent_in_page(&page), &accepted))
    }

    /// `giveUp(problem)`: the project goes back to what it was, here and there.
    async fn give_up(&self, problem: String) -> Outcome<Result<Value, String>> {
        let at = self.store.now();
        self.store.write(|c| {
            c.execute(
                "UPDATE projects SET adopting_at = NULL, updated_at = ?1 WHERE projects.id = ?2",
                rusqlite::params![at, self.project_id],
            )
        })?;
        // Best effort, and deliberately not checked.
        let request = json!({
            "project": self.wire_now()?,
            "keyNextValue": 0,
            "final": false,
            "abandon": true,
            "page": Value::Object(empty_page()),
        });
        let _ = self.handover.send(request).await;
        Ok(Err(problem))
    }

    /// Sends `rows` a page at a time under `list`, noting each once it has landed; the count sent.
    async fn pages(
        &mut self,
        list: &str,
        rows: &[Value],
        size: usize,
        mut landed: impl FnMut(&mut Sent, &Value),
    ) -> Step<usize> {
        for page in chunks(rows, size) {
            let mut part = Map::new();
            part.insert(list.to_owned(), Value::Array(page.clone()));
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Err(problem));
            }
            for row in &page {
                landed(&mut self.sent, row);
            }
        }
        Ok(Ok(rows.len()))
    }

    /// `sweep()`: everything not yet sent, in dependency order; how many rows it sent.
    async fn sweep(&mut self) -> Step<usize> {
        let mut carried = 0;
        let project_id = self.project_id.to_owned();

        // The structure, every pass.
        let types = self
            .store
            .read(|c| reads::project_item_types(c, &project_id))?;
        let pipelines: Vec<Value> = self
            .store
            .read(|c| reads::project_pipelines(c, &project_id))?
            .into_iter()
            .map(|mut pipeline| {
                if let Some(steps) = pipeline.get_mut("steps").and_then(Value::as_array_mut) {
                    for step in steps {
                        let owner = self.as_person(field(step, "ownerPersonId"));
                        step["ownerPersonId"] = owner;
                    }
                }
                pipeline
            })
            .collect();
        let mut structural = Map::new();
        structural.insert("itemTypes".into(), Value::Array(types));
        structural.insert("pipelines".into(), Value::Array(pipelines));
        if let Some(problem) = self.send(structural, false).await? {
            return Ok(Err(problem));
        }

        let skills: Vec<Value> = self
            .store
            .read(|c| reads::project_skills(c, &project_id))?
            .into_iter()
            .filter(|skill| {
                stale(
                    &self.sent.skills,
                    &text(field(skill, "id")),
                    field(skill, "updatedAt"),
                )
            })
            .collect();
        match self
            .pages("skills", &skills, PAGE_SKILLS, |sent, skill| {
                sent.skills
                    .insert(text(field(skill, "id")), number(field(skill, "updatedAt")));
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        let agents: Vec<Value> = self
            .store
            .read(|c| reads::project_agents(c, &project_id))?
            .into_iter()
            .filter(|agent| {
                stale(
                    &self.sent.agents,
                    &text(field(agent, "id")),
                    field(agent, "updatedAt"),
                )
            })
            .collect();
        match self
            .pages("agents", &agents, PAGE_AGENTS, |sent, agent| {
                sent.agents
                    .insert(text(field(agent, "id")), number(field(agent, "updatedAt")));
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        let items: Vec<Value> = self
            .store
            .read(|c| reads::project_items(c, &project_id))?
            .into_iter()
            .filter(|item| {
                stale(
                    &self.sent.items,
                    &text(field(item, "id")),
                    field(item, "updatedAt"),
                )
            })
            .collect();
        for page in chunks(&items, PAGE_ITEMS) {
            let mapped: Vec<Value> = page
                .iter()
                .map(|item| {
                    let mut item = item.clone();
                    item["createdBy"] = self.as_person(field(&item, "createdBy"));
                    item["assigneeId"] = self.as_person(field(&item, "assigneeId"));
                    item
                })
                .collect();
            let mut part = Map::new();
            part.insert("items".into(), Value::Array(mapped));
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Err(problem));
            }
            for item in &page {
                self.sent
                    .items
                    .insert(text(field(item, "id")), number(field(item, "updatedAt")));
            }
            carried += page.len();
        }

        let item_ids = self
            .store
            .read(|c| reads::project_item_ids(c, &project_id))?;

        // The runs, then their transcripts.
        let mut new_runs = Vec::new();
        for run_id in self.store.read(|c| reads::item_run_ids(c, &item_ids))? {
            if let Some(run) = runs::get_run(self.store, &run_id)?
                && stale(&self.sent.runs, &run_id, field(&run, "updatedAt"))
            {
                new_runs.push(run);
            }
        }
        for page in chunks(&new_runs, PAGE_RUNS) {
            let mut commands = Vec::new();
            for run in &page {
                let updated_at = number(field(run, "updatedAt"));
                commands.push(
                    run_command::as_run_command(run.clone(), self.store.new_id(), updated_at)
                        .map_err(Thrown)?,
                );
            }
            let mut part = Map::new();
            part.insert("runs".into(), Value::Array(commands));
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Err(problem));
            }
            for run in &page {
                self.sent
                    .runs
                    .insert(text(field(run, "id")), number(field(run, "updatedAt")));
            }
            carried += page.len();
        }
        for run in &new_runs {
            let run_id = text(field(run, "id"));
            let transcript = self.store.read(|c| reads::run_transcript(c, &run_id))?;
            for page in chunks(&transcript, PAGE_EVENTS) {
                let mut part = Map::new();
                part.insert(
                    "runEvents".into(),
                    json!([{ "runId": run_id, "events": page }]),
                );
                if let Some(problem) = self.send(part, false).await? {
                    return Ok(Err(problem));
                }
                carried += page.len();
            }
        }

        let moves: Vec<Value> = self
            .store
            .read(|c| reads::item_transitions(c, &item_ids))?
            .into_iter()
            .filter(|one| !self.sent.transitions.contains(&text(field(one, "id"))))
            .collect();
        match self
            .pages("transitions", &moves, PAGE_TRANSITIONS, |sent, one| {
                sent.transitions.insert(text(field(one, "id")));
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        let comments: Vec<Value> = self
            .store
            .read(|c| reads::item_comments(c, &item_ids))?
            .into_iter()
            .filter(|comment| {
                let pinned = field(comment, "pinned") == true;
                self.sent
                    .comments
                    .get(&text(field(comment, "commentId")))
                    .is_none_or(|before| *before != pinned)
            })
            .collect();
        match self
            .pages("comments", &comments, PAGE_COMMENTS, |sent, comment| {
                sent.comments.insert(
                    text(field(comment, "commentId")),
                    field(comment, "pinned") == true,
                );
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        let mention_key = |mention: &Value| {
            format!(
                "{}|{}|{}",
                text(field(mention, "commentId")),
                text(field(mention, "targetType")),
                field(mention, "targetId").as_str().unwrap_or("")
            )
        };
        let mention_state = |mention: &Value| {
            format!(
                "{}|{}",
                text(field(mention, "status")),
                field(mention, "addressedBy").as_str().unwrap_or("")
            )
        };
        let mentions: Vec<Value> = self
            .store
            .read(|c| reads::item_mentions(c, &item_ids))?
            .into_iter()
            .map(|mut mention| {
                if field(&mention, "targetType") == "human" {
                    mention["targetId"] = self.as_person(field(&mention, "targetId"));
                }
                mention
            })
            .filter(|mention| {
                self.sent
                    .mentions
                    .get(&mention_key(mention))
                    .is_none_or(|before| *before != mention_state(mention))
            })
            .collect();
        match self
            .pages("mentions", &mentions, PAGE_MENTIONS, |sent, mention| {
                sent.mentions
                    .insert(mention_key(mention), mention_state(mention));
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        // What the packs know about those items, and the graph that decides what may run.
        let extensions = self.store.read(|c| reads::item_extensions(c, &item_ids))?;
        let (edges, severed) = self.store.read(|c| reads::project_deps(c, &item_ids))?;
        if !severed.is_empty() {
            return Ok(Err(format!(
                "Moving \"{}\" would cut a dependency it has on work that is staying here: {}. \
                 Move those together, or take the dependency off first.",
                text(field(&self.project, "name")),
                severed.join("; ")
            )));
        }
        let extension_key = |one: &Value| {
            format!(
                "{}:{}",
                text(field(one, "itemId")),
                text(field(one, "extension"))
            )
        };
        let stale_extensions: Vec<Value> = extensions
            .into_iter()
            .filter(|one| {
                stale(
                    &self.sent.items,
                    &extension_key(one),
                    field(one, "updatedAt"),
                )
            })
            .collect();
        let shape: Vec<String> = edges
            .iter()
            .map(|edge| {
                format!(
                    "{}>{}",
                    text(field(edge, "itemId")),
                    text(field(edge, "dependsOnId"))
                )
            })
            .collect();
        let shape = shape.join(",");
        let graph_changed = self.sent.graph.as_deref() != Some(shape.as_str());
        if !stale_extensions.is_empty() || graph_changed {
            let mut part = Map::new();
            part.insert("extensions".into(), Value::Array(stale_extensions.clone()));
            part.insert("deps".into(), Value::Array(edges));
            part.insert("graph".into(), json!(graph_changed));
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Err(problem));
            }
            for one in &stale_extensions {
                self.sent
                    .items
                    .insert(extension_key(one), number(field(one, "updatedAt")));
            }
            self.sent.graph = Some(shape);
            carried += stale_extensions.len() + usize::from(graph_changed);
        }

        let memories: Vec<Value> = self
            .store
            .read(|c| reads::project_memories(c, &project_id))?
            .into_iter()
            .filter(|entry| {
                stale(
                    &self.sent.memories,
                    &text(field(entry, "id")),
                    field(entry, "updatedAt"),
                )
            })
            .collect();
        match self
            .pages("memories", &memories, PAGE_MEMORIES, |sent, entry| {
                sent.memories
                    .insert(text(field(entry, "id")), number(field(entry, "updatedAt")));
            })
            .await?
        {
            Ok(count) => carried += count,
            Err(problem) => return Ok(Err(problem)),
        }

        // The jobs and what they have already done, together.
        let jobs = self.store.read(|c| reads::project_jobs(c, &project_id))?;
        let occurrences = self
            .store
            .read(|c| reads::project_occurrences(c, &project_id))?;
        if !jobs.is_empty() || !occurrences.is_empty() {
            let jobs: Vec<Value> = jobs
                .into_iter()
                .map(|mut job| {
                    let owner = self.as_person(field(&job, "ownerId"));
                    if !owner.is_null() {
                        job["ownerId"] = owner;
                    }
                    job
                })
                .collect();
            let mut part = Map::new();
            part.insert("jobs".into(), Value::Array(jobs));
            part.insert("occurrences".into(), Value::Array(occurrences));
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Err(problem));
            }
        }

        // And last the files, one per request.
        let files: Vec<Value> = self
            .store
            .read(|c| reads::project_attachments(c, &item_ids))?
            .into_iter()
            .filter(|file| !self.sent.files.contains(&text(field(file, "id"))))
            .collect();
        if let Some(problem) = self.send_files(&files).await? {
            return Ok(Err(problem));
        }
        for file in &files {
            self.sent.files.insert(text(field(file, "id")));
        }
        carried += files.len();
        Ok(Ok(carried))
    }

    /// `sendFiles(files, store, send)`: every file on the project, one request each.
    async fn send_files(&mut self, files: &[Value]) -> Outcome<Option<String>> {
        if files.is_empty() {
            return Ok(None);
        }
        if !self.handover.has_files() {
            return Ok(Some(format!(
                "This project has {} file(s) and EO has nowhere to read them from, so it will not move it without them.",
                files.len()
            )));
        }
        for file in files {
            let path = text(field(file, "storagePath"));
            let Some(bytes) = self.handover.read_file(&path) else {
                return Ok(Some(format!(
                    "EO could not find the file \"{}\" on this machine, so it will not move this project without it.",
                    text(field(file, "name"))
                )));
            };
            use base64::Engine as _;
            let mut part = Map::new();
            part.insert(
                "attachments".into(),
                json!([{
                    "id": field(file, "id"),
                    "itemId": field(file, "itemId"),
                    "commentId": field(file, "commentId"),
                    "name": field(file, "name"),
                    "mimeType": field(file, "mimeType"),
                    "size": field(file, "size"),
                    "createdAt": field(file, "createdAt"),
                    "dataBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
                }]),
            );
            if let Some(problem) = self.send(part, false).await? {
                return Ok(Some(problem));
            }
        }
        Ok(None)
    }
}

/// `getProject(db, id)`, as much of it as a move reads: `None` for a project that is not here.
pub fn project_row(store: &Store, project_id: &str) -> Outcome<Option<Value>> {
    store.read(|c| {
        Ok(first(
            c,
            "SELECT id, name, key_prefix, managed_at, adopting_at, created_at, updated_at FROM projects WHERE projects.id = ?1",
            &[bound(project_id)],
        )?
        .map(|row| {
            json!({
                "id": js(&row[0]),
                "name": js(&row[1]),
                "keyPrefix": js(&row[2]),
                "managedAt": js(&row[3]),
                "adoptingAt": js(&row[4]),
                "createdAt": js(&row[5]),
                "updatedAt": js(&row[6]),
            })
        }))
    })
}

/// `ensureLocalPerson(db, personId, name, at)`: a `people` row for the person who signed in,
/// where this machine has none.
fn ensure_local_person(store: &Store, person_id: &str, name: &str, at: i64) -> Outcome<()> {
    let created_at = store.now();
    store.write(|c| {
        let here = first(c, "SELECT id FROM people WHERE people.id = ?1", &[bound(person_id)])?;
        if here.is_none() {
            c.execute(
                "INSERT INTO people (id, name, email, created_at, is_admin, invited_at, accepted_at, credential_kind, \
                 password_hash, invite_code_hash, invite_expires_at) VALUES (?1, ?2, NULL, ?3, 0, NULL, ?4, NULL, NULL, NULL, NULL)",
                rusqlite::params![person_id, name, created_at, at],
            )?;
        }
        Ok(())
    })
}

/// `moveProjectToRecord(options)`: the counts the record holds, or why the project is still here.
pub async fn move_project_to_record(
    store: &Store,
    handover: &dyn Handover,
    project_id: &str,
    person_id: &str,
    person_name: Option<&str>,
) -> Outcome<Result<Value, String>> {
    let Some(project) = project_row(store, project_id)? else {
        return Ok(Err("EO has no project with that id.".into()));
    };
    let name = text(field(&project, "name"));
    if !field(&project, "managedAt").is_null() {
        return Ok(Err(format!("\"{name}\" is already on the record.")));
    }

    // Nothing on it may be running.
    let busy = store.read(|c| {
        Ok(first(
            c,
            "SELECT runs.id FROM runs INNER JOIN items ON items.id = runs.item_id \
             WHERE runs.status IN ('queued', 'running') AND items.project_id = ?1 LIMIT 1",
            &[bound(project_id)],
        )?
        .is_some())
    })?;
    if busy {
        return Ok(Err(format!(
            "Something is still running on \"{name}\", so EO will not move it yet — \
             a run that finished half way through would write its result somewhere the record could not follow. Try again when it is done."
        )));
    }

    ensure_local_person(store, person_id, person_name.unwrap_or("you"), store.now())?;

    // `beginAdoption`: the middle of the move begins, and the local scheduler lets go.
    let at = store.now();
    let began = store.write(|c| {
        Ok(c.execute(
            "UPDATE projects SET adopting_at = ?1, updated_at = ?1 WHERE projects.id = ?2 \
             AND projects.managed_at IS NULL AND projects.adopting_at IS NULL",
            rusqlite::params![at, project_id],
        )? > 0)
    })?;
    if !began {
        return Ok(Err(format!("EO is already moving \"{name}\".")));
    }

    let mut moving = Move {
        store,
        handover,
        project_id,
        person_id,
        project,
        skipped: Vec::new(),
        sent: Sent::default(),
    };

    let mut quiet = false;
    for _ in 0..PASSES {
        match moving.sweep().await? {
            Err(problem) => return moving.give_up(problem).await,
            Ok(carried) => quiet = carried == 0,
        }
        if quiet {
            break;
        }
    }
    if !quiet {
        return moving
            .give_up(format!(
                "Work kept arriving on \"{name}\" while EO was moving it, so it has stopped rather than move an incomplete copy."
            ))
            .await;
    }
    if let Some(problem) = moving.send(Map::new(), true).await? {
        return moving.give_up(problem).await;
    }

    // And the same instant, here.
    let local_person = LOCAL_PERSON_ID;
    store.write(|c| reads::adopt_local_person_rows(c, project_id, local_person, person_id))?;
    let item_ids = store.read(|c| reads::project_item_ids(c, project_id))?;
    for run_id in store.read(|c| reads::item_run_ids(c, &item_ids))? {
        let Some(run) = runs::get_run(store, &run_id)? else {
            continue;
        };
        let seq = run_events::highest_run_event_seq(store, &run_id)?;
        runs::mark_run_synced(store, &run_id, &seq, field(&run, "status"))?;
    }
    let at = store.now();
    let marked = store.write(|c| {
        Ok(c.execute(
            "UPDATE projects SET managed_at = ?1, kept_local_at = NULL, adopting_at = NULL, owner_id = ?2, updated_at = ?1 \
             WHERE projects.id = ?3",
            rusqlite::params![at, person_id, project_id],
        )? > 0)
    })?;
    if !marked {
        return moving
            .give_up("EO lost track of that project part way through moving it.".into())
            .await;
    }
    // Where every watch on its items stands (EO-456), queued for the record now that it owns them.
    let moved: HashSet<&String> = item_ids.iter().collect();
    let watches =
        store.read(|c| crate::core::repo::watches::watches(c, "FROM item_watches", &[]))?;
    for watch in watches {
        let item_id = text(field(&watch, "itemId"));
        if !moved.contains(&item_id) {
            continue;
        }
        let mut command = json!({ "kind": "watch", "id": store.new_id() });
        for key in [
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
            command[key] = field(&watch, key).clone();
        }
        command["updatedAt"] = json!(0);
        crate::core::record::queue::enqueue_watch_command(store, &command, &item_id, store.now())?;
    }

    // One last look, for the round trip that made it live: said rather than failed.
    let _late = moving.sweep().await?;
    let mut counted = match store.read(|c| reads::count_project_rows(c, project_id))? {
        Value::Object(counts) => counts,
        _ => Map::new(),
    };
    counted.insert("skipped".into(), Value::Array(moving.skipped));
    Ok(Ok(Value::Object(counted)))
}
