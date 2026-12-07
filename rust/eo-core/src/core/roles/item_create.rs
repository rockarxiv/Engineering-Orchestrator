//! An item a role files (`createItem`, `creationRefusal` in `db/repos/itemsRepo.ts`, KAN-129,
//! EO-610), and the reads the filing doors make on the way: an item by key or by Jira key, a
//! project's repositories, and whether a story may carry the branch it names (`storyBranchRefusal`,
//! `storyGitState` in `roles/refine.ts`, EO-364, EO-365).
//!
//! `createItem` is judged, then written: the type is resolved and the pipeline's entry rules are
//! asked of the item as it would enter before anything is minted, so a refusal leaves nothing
//! behind (no key handed out). A `module` entry rule is judged as the TypeScript judges one asked
//! outside a door that ran module checks first (`moduleVerdict` with no door: the check "cannot
//! run where this item is arriving from"); the doors that run them are the approval door and the
//! submit tools, which are W7d's.

use std::sync::Mutex;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::core::jobs::branch::{Subject, branch_name_problem, works_on_a_branch};
use crate::core::jobs::entry::{Arrival, Creating, Verdicts};
use crate::core::jobs::item::{ItemType as JobItemType, NewItem};
use crate::core::jobs::rows::LOCAL_PERSON_ID;
use crate::core::store::sql::{bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store, items, refuse};

use super::intake::{ItemType, resolve_item_type};
use super::{field, template, thrown};

/// `DEFAULT_KEY_PREFIX` (`itemsRepo.ts`).
const DEFAULT_KEY_PREFIX: &str = "EO";

// ── Reads ───────────────────────────────────────────────────────────

/// `getItem(db, id)` on a connection already held.
pub(crate) fn item_on(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    items::get_item(connection, id)
}

/// `getItemByKey(db, key)`: the item with that key, archived or not.
pub fn get_item_by_key(store: &Store, key: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let Some(row) = first(
            connection,
            "SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.key = ?1",
            &[bound(key)],
        )?
        else {
            return Ok(None);
        };
        item_on(connection, &template(Some(&js(&row[0]))))
    })
}

/// `getItemByJiraKey(db, jiraKey)`: the item mirroring that issue, archived or not.
pub fn get_item_by_jira_key(store: &Store, jira_key: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let Some(row) = first(
            connection,
            "SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             INNER JOIN item_extensions ON (item_extensions.item_id = items.id AND item_extensions.extension = 'jira') \
             WHERE json_extract(item_extensions.data, '$.key') = ?1",
            &[bound(jira_key)],
        )?
        else {
            return Ok(None);
        };
        item_on(connection, &template(Some(&js(&row[0]))))
    })
}

/// A repository on a project, as `projectWorkspaceList` lists one with its `workspaceLabel`.
pub struct Member {
    pub id: String,
    pub label: String,
}

/// `projectWorkspaceList(db, projectId)` (none for no project), each with its label.
pub fn project_members(store: &Store, project_id: &Value) -> Outcome<Vec<Member>> {
    let Some(project) = project_id.as_str() else {
        return Ok(Vec::new());
    };
    store.read(|connection| {
        Ok(
            crate::core::jobs::item::project_workspaces(connection, Some(project))?
                .into_iter()
                .map(|workspace| Member {
                    id: workspace.id,
                    label: workspace.label,
                })
                .collect(),
        )
    })
}

/// `getItemType(db, id)?.label`.
pub fn type_label(store: &Store, type_id: &Value) -> Outcome<String> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT label FROM item_types WHERE item_types.id = ?1",
            &[bind(type_id)],
        )?
        .map_or_else(String::new, |row| template(Some(&js(&row[0])))))
    })
}

/// An `ItemTypeName` (a bare slug, or `{ packSlug, slug }`) as `resolveItemType` is asked it.
pub fn type_name(name: &Value) -> (String, Option<String>) {
    match name {
        Value::String(slug) => (slug.clone(), None),
        other => (
            template(field(other, "slug")),
            Some(template(field(other, "packSlug"))),
        ),
    }
}

/// `resolveItemType(db, projectId, name)` for an `ItemTypeName`.
pub fn resolve_type(
    store: &Store,
    project_id: &Value,
    name: &Value,
) -> Outcome<Result<ItemType, String>> {
    let (slug, pack) = type_name(name);
    resolve_item_type(store, project_id, &slug, pack.as_deref())
}

// ── Branches (`roles/refine.ts`) ────────────────────────────────────

/// What `worksOnABranch` is asked of an item about to be created.
pub struct Landing<'a> {
    pub container: bool,
    pub workspace_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub step_id: &'a str,
}

fn works_on_a_branch_at(store: &Store, landing: &Landing<'_>) -> Outcome<bool> {
    store.read(|connection| {
        works_on_a_branch(
            connection,
            &Subject {
                container: landing.container,
                workspace_id: landing.workspace_id,
                project_id: landing.project_id,
                step_id: landing.step_id,
            },
        )
    })
}

/// `storyBranchRefusal(db, title, branches, subject)`: the base branch's refusal, then the
/// existing branch's (`baseBranchRefusal`, `existingBranchRefusal`).
pub fn story_branch_refusal(
    store: &Store,
    title: &str,
    base_branch: Option<&str>,
    existing_branch: Option<&str>,
    landing: &Landing<'_>,
) -> Outcome<Option<String>> {
    if let Some(base) = base_branch {
        if let Some(problem) = branch_name_problem(base) {
            return Ok(Some(format!(
                "\"{title}\" names a base branch EO cannot use. {problem}"
            )));
        }
        if !works_on_a_branch_at(store, landing)? {
            return Ok(Some(format!(
                "\"{title}\" names `{base}` as its base branch, but it would land on a step that does not work on a branch of a git repository, so there is no branch to cut from it. Leave the base branch out, or put it on a pipeline that works on a branch."
            )));
        }
    }
    let Some(branch) = existing_branch else {
        return Ok(None);
    };
    if let Some(problem) = branch_name_problem(branch) {
        return Ok(Some(format!(
            "\"{title}\" names an existing branch EO cannot use. {problem}"
        )));
    }
    if !works_on_a_branch_at(store, landing)? {
        return Ok(Some(format!(
            "\"{title}\" names `{branch}` as the branch to work on, but it would land on a step that does not work on a branch of a git repository, so there is nothing to check it out in. Leave the branch out, or put it on a pipeline that works on a branch."
        )));
    }
    Ok(None)
}

/// `storyGitState({ baseBranch, existingBranch, reference, reviewers })`: the `git` extension a
/// new item is created with, or `None` where it names none of them.
pub fn story_git_state(
    base_branch: Option<&str>,
    existing_branch: Option<&str>,
    reference: Option<&str>,
    reviewers: Option<&Value>,
) -> Option<Value> {
    if base_branch.is_none()
        && existing_branch.is_none()
        && reference.is_none()
        && reviewers.is_none()
    {
        return None;
    }
    let mut git = Map::new();
    if let Some(base) = base_branch {
        git.insert("baseBranch".into(), json!(base));
    }
    if let Some(branch) = existing_branch {
        git.insert("branch".into(), json!(branch));
        git.insert("namedBranch".into(), Value::Bool(true));
    }
    if let Some(reference) = reference {
        git.insert("reference".into(), json!(reference));
    }
    if let Some(reviewers) = reviewers {
        git.insert("reviewers".into(), reviewers.clone());
    }
    Some(Value::Object(git))
}

// ── Entry rules (`creationRefusal`) ─────────────────────────────────

/// `z.string().min(1)`.
fn filled_string(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
        .cloned()
}

/// `z.number().int().positive()`, a safe integer.
fn positive_integer(value: Option<&Value>) -> Option<Value> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    (number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0 && number > 0.0)
        .then(|| crate::ported::js::number(number))
}

/// `EntryRulesSchema.safeParse(value).data`.
pub(super) fn entry_rules_of(value: &Value) -> Option<Vec<Value>> {
    value
        .as_array()?
        .iter()
        .map(|rule| {
            let rule = rule.as_object()?;
            let mut out = Map::new();
            out.insert("kind".to_owned(), filled_string(rule.get("kind"))?);
            for key in ["field", "module"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), filled_string(Some(value))?);
                }
            }
            for key in ["moduleVersion", "timeoutMs"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), positive_integer(Some(value))?);
                }
            }
            if let Some(types) = rule.get("types") {
                let types = types.as_array()?;
                if types.is_empty() {
                    return None;
                }
                let types = types
                    .iter()
                    .map(|kind| filled_string(Some(kind)))
                    .collect::<Option<Vec<_>>>()?;
                out.insert("types".to_owned(), Value::Array(types));
            }
            if let Some(message) = rule.get("message") {
                out.insert("message".to_owned(), filled_string(Some(message))?);
            }
            Some(Value::Object(out))
        })
        .collect()
}

/// The core's ids for a write that may file a pipeline version on the way (`versionForArrival`
/// may write the version a pipeline never had): one minted by the store beforehand, then fresh
/// ones.
struct Lent(Mutex<Option<String>>);

impl Ids for Lent {
    fn new_id(&self) -> String {
        self.0
            .lock()
            .ok()
            .and_then(|mut lent| lent.take())
            .unwrap_or_else(crate::core::ids::uuidv7)
    }
}

/// `entryRulesForArrival(db, pipelineId, stepId)`: the live rules, or, for an arrival at a
/// retired step, those of the version that still holds it.
fn entry_rules_for_arrival(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline_id: &str,
    step_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let live = match first(
        connection,
        "SELECT entry_rules FROM pipelines WHERE id = ?1",
        &[bound(pipeline_id)],
    )? {
        None => Vec::new(),
        Some(row) => {
            entry_rules_of(&json_column(&row[0], "pipelines.entry_rules")?).unwrap_or_default()
        }
    };
    let retired = first(
        connection,
        "SELECT 1 FROM pipeline_steps WHERE pipeline_id = ?1 AND id = ?2 AND retired_version IS NOT NULL",
        &[bound(pipeline_id), bound(step_id)],
    )?;
    if retired.is_none() {
        return Ok(live);
    }
    let Some(version) = crate::core::jobs::versions::version_for_arrival(
        connection,
        ids,
        now,
        pipeline_id,
        step_id,
    )?
    else {
        return Ok(live);
    };
    let version_id = version.id.clone();
    if crate::core::jobs::versions::stored_snapshot(connection, &version_id)?.is_none() {
        return Ok(live);
    }
    let rules = first(
        connection,
        "SELECT entry_rules FROM pipeline_versions WHERE id = ?1",
        &[version_id],
    )?
    .map(|row| json_column(&row[0], "pipeline_versions.entry_rules"))
    .transpose()?
    .unwrap_or(Value::Null);
    Ok(entry_rules_of(&rules).unwrap_or_default())
}

/// `registry.entryRuleKinds`, as the evaluator reads a `Map`.
fn entry_rule_kinds() -> Value {
    let entries: Vec<Value> = crate::ported::registry::entry_rule_kinds()
        .iter()
        .map(|kind| {
            json!([kind.kind, { "kind": kind.kind, "noun": kind.noun, "extension": kind.extension, "property": kind.property }])
        })
        .collect();
    json!({ "$map": entries })
}

/// `resolvePipelineId(db, input)`: what the input names, else its step's pipeline, else none.
fn pipeline_of(connection: &Connection, input: &Value) -> rusqlite::Result<Value> {
    if let Some(pipeline) = field(input, "pipelineId") {
        return Ok(pipeline.clone());
    }
    let step = field(input, "stepId").cloned().unwrap_or(Value::Null);
    if step.is_null() {
        return Ok(Value::Null);
    }
    match first(
        connection,
        "SELECT pipeline_id FROM pipeline_steps WHERE pipeline_steps.id = ?1",
        &[bind(&step)],
    )? {
        Some(row) => Ok(js(&row[0])),
        None => Err(refuse(format!(
            "no pipeline step \"{}\" — a ticket cannot start on a step that does not exist",
            template(Some(&step))
        ))),
    }
}

fn nullish<'a>(input: &'a Value, key: &str) -> Option<&'a Value> {
    field(input, key).filter(|value| !value.is_null())
}

/// `creationRefusal(db, input, type)`: why the pipeline's entry rules refuse the item this input
/// would create — the data rules first, then the module rules — or `None`.
pub fn creation_refusal(
    store: &Store,
    input: &Value,
    item_type: &ItemType,
) -> Outcome<Option<String>> {
    let lent = Lent(Mutex::new(Some(store.new_id())));
    let now = store.now();
    store.read(|connection| {
        let pipeline = pipeline_of(connection, input)?;
        let Some(pipeline_id) = pipeline.as_str() else {
            return Ok(None);
        };
        if nullish(input, "trialAt").is_some() || nullish(input, "previewAt").is_some() {
            return Ok(None);
        }
        let step_id = template(nullish(input, "stepId"));
        let rules = entry_rules_for_arrival(connection, &lent, now, pipeline_id, &step_id)?;
        let pipeline_name = crate::core::jobs::rows::pipeline(connection, pipeline_id)?
            .map_or_else(|| "This pipeline".to_owned(), |found| found.name);
        let qualified = format!("{}:{}", item_type.pack_slug, item_type.slug);
        let declared: Vec<String> = item_type.spec_shape["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default();
        if !rules.is_empty() {
            let facts = json!({
                "itemType": qualified,
                "body": nullish(input, "body").cloned().unwrap_or(Value::Null),
                "spec": nullish(input, "spec").cloned().unwrap_or(Value::Null),
                "hasWorkspace": nullish(input, "workspaceId").is_some(),
                "declaredFields": declared,
                "extensions": {
                    "jira": { "key": nullish(input, "jiraKey").cloned().unwrap_or(Value::Null) },
                    "git": nullish(input, "git").cloned().unwrap_or_else(|| json!({})),
                },
            });
            let refused = entryrules_rs::port::entry_refusal(
                pipeline_name.clone(),
                Value::Array(rules.clone()),
                facts,
                Some(entry_rule_kinds()),
            )
            .map_err(refuse)?;
            if let Value::String(refusal) = refused {
                return Ok(Some(refusal));
            }
        }
        // The module rules: with the verdicts of the creation door being run, or as one asked
        // where no door ran them first.
        let as_job = NewItem {
            type_name: qualified.clone(),
            title: template(field(input, "title")),
            body: nullish(input, "body").map(|body| template(Some(body))),
            spec: nullish(input, "spec").cloned(),
            project_id: nullish(input, "projectId").map(|id| template(Some(id))),
            workspace_id: nullish(input, "workspaceId").map(|id| template(Some(id))),
            pipeline_id: pipeline_id.to_owned(),
            step_id,
            created_by: nullish(input, "createdBy")
                .map_or_else(|| LOCAL_PERSON_ID.to_owned(), |by| template(Some(by))),
            git: nullish(input, "git").cloned(),
        };
        let job_type = JobItemType {
            id: template(Some(&item_type.id)),
            container: item_type.container,
            qualified,
            declared_fields: declared,
        };
        let creating = Creating {
            parent_id: nullish(input, "parentId").map(|id| template(Some(id))),
            priority: nullish(input, "priority").cloned(),
            jira: jira_as_it_would_enter(connection, input)?,
        };
        let door = AT_DOOR.with(|at| at.borrow().as_ref().map(|at| at.door.clone()));
        let Some(arrival) = crate::core::jobs::entry::arrival_at(
            connection,
            door.as_deref().unwrap_or("creation"),
            &as_job,
            &job_type,
            rules,
            pipeline_name,
            creating,
        )?
        else {
            return Ok(None);
        };
        Ok(AT_DOOR.with(|at| {
            let mut at = at.borrow_mut();
            let Some(at) = at.as_mut() else {
                return crate::core::jobs::entry::module_verdict(&arrival, None);
            };
            match crate::core::jobs::entry::door_verdict(&arrival, &at.verdicts, at.last) {
                Some(verdict) => verdict,
                None => {
                    if !at
                        .pending
                        .iter()
                        .any(|each| each.fingerprint == arrival.fingerprint)
                    {
                        at.pending.push(arrival);
                    }
                    Some(PENDING.to_owned())
                }
            }
        }))
    })
}

/// `PENDING`: what a check yet to run refuses with; never shown, since the door runs it and tries
/// again.
const PENDING: &str = "An entry check is still to run.";

/// The creation door being run now (`DoorVerdicts`): the verdicts reached so far, the arrivals
/// met without one, and whether these are all there will be.
struct AtDoor {
    door: String,
    verdicts: Verdicts,
    pending: Vec<Arrival>,
    last: bool,
}

thread_local! {
    /// `atDoor`: the door whose body is running on this thread, or none. The core writes on one
    /// thread and a door's body is synchronous, as the TypeScript's module-level `atDoor` is.
    static AT_DOOR: std::cell::RefCell<Option<AtDoor>> = const { std::cell::RefCell::new(None) };
}

/// `runWithEntryVerdicts(door, verdicts, body, { final })`: `body` run with the module verdicts
/// reached so far, answered with what it returned and the arrivals it met with none.
pub fn run_with_entry_verdicts<T>(
    door: &str,
    verdicts: &Verdicts,
    last: bool,
    body: impl FnOnce() -> T,
) -> (T, Vec<Arrival>) {
    let previous = AT_DOOR.with(|at| {
        at.borrow_mut().replace(AtDoor {
            door: door.to_owned(),
            verdicts: verdicts.clone(),
            pending: Vec::new(),
            last,
        })
    });
    // Put back however `body` ends, as the TypeScript's `finally` does.
    struct Restore(Option<Option<AtDoor>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                AT_DOOR.with(|at| *at.borrow_mut() = previous);
            }
        }
    }
    let restore = Restore(Some(previous));
    let result = body();
    let here = AT_DOOR.with(|at| at.borrow_mut().take());
    drop(restore);
    (result, here.map(|at| at.pending).unwrap_or_default())
}

/// The `jira` extension `itemAsItWouldEnter` gives the item, or `None` where it is the default
/// (`isDefaultJiraState`): its key, no id, the sync it would be created with, no pull pending.
fn jira_as_it_would_enter(
    connection: &Connection,
    input: &Value,
) -> rusqlite::Result<Option<Value>> {
    let key = nullish(input, "jiraKey").cloned().unwrap_or(Value::Null);
    let id = nullish(input, "jiraId").cloned().unwrap_or(Value::Null);
    let sync = match nullish(input, "jiraSync") {
        Some(sync) => sync.as_bool().unwrap_or(true),
        None => match nullish(input, "parentId") {
            Some(parent) => parent_sync(connection, parent)?,
            None => true,
        },
    };
    if key.is_null() && id.is_null() && sync {
        return Ok(None);
    }
    Ok(Some(
        json!({ "key": key, "id": id, "sync": sync, "pullPending": false }),
    ))
}

// ── Writing it ──────────────────────────────────────────────────────

/// `keyPrefixFor(db, workspaceId, projectId)`.
fn key_prefix_for(
    connection: &Connection,
    workspace: &Value,
    project: &Value,
) -> rusqlite::Result<String> {
    if !project.is_null()
        && let Some(row) = first(
            connection,
            "SELECT key_prefix FROM projects WHERE projects.id = ?1",
            &[bind(project)],
        )?
    {
        return Ok(template(Some(&js(&row[0]))));
    }
    if !workspace.is_null()
        && let Some(row) = first(
            connection,
            "SELECT projects.key_prefix FROM workspaces INNER JOIN projects ON projects.id = workspaces.project_id WHERE workspaces.id = ?1",
            &[bind(workspace)],
        )?
    {
        return Ok(template(Some(&js(&row[0]))));
    }
    Ok(DEFAULT_KEY_PREFIX.to_owned())
}

/// `mintKey(db, prefix)`.
fn mint_key(connection: &Connection, prefix: &str) -> rusqlite::Result<String> {
    let next: i64 = connection.query_row(
        "INSERT INTO key_counters (prefix, next_value) VALUES (?1, 1) \
         ON CONFLICT (prefix) DO UPDATE SET next_value = key_counters.next_value + 1 RETURNING next_value",
        [prefix],
        |row| row.get(0),
    )?;
    Ok(format!("{prefix}-{next}"))
}

/// `assigneeOnArrival(db, stepFor(db, stepId))`: a human step's person, the local person on a
/// solo installation, or nobody.
fn assignee_on_arrival(connection: &Connection, step_id: &Value) -> rusqlite::Result<Value> {
    if step_id.is_null() {
        return Ok(Value::Null);
    }
    let Some(step) = first(
        connection,
        "SELECT type, owner_person_id, owner_group_id FROM pipeline_steps WHERE pipeline_steps.id = ?1",
        &[bind(step_id)],
    )?
    else {
        return Ok(Value::Null);
    };
    if js(&step[0]).as_str() != Some("user") {
        return Ok(Value::Null);
    }
    if let Value::String(person) = js(&step[1]) {
        return Ok(Value::String(person));
    }
    if !matches!(step[2], Sql::Null) {
        return Ok(Value::Null);
    }
    let people: i64 = connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))?;
    Ok(if people <= 1 {
        json!(LOCAL_PERSON_ID)
    } else {
        Value::Null
    })
}

/// `jiraStateFor(db, parentId).sync`, for `resolveJiraSync`.
fn parent_sync(connection: &Connection, parent: &Value) -> rusqlite::Result<bool> {
    let Some(row) = first(
        connection,
        "SELECT data FROM item_extensions WHERE (item_extensions.item_id = ?1 AND item_extensions.extension = 'jira')",
        &[bind(parent)],
    )?
    else {
        return Ok(true);
    };
    let data = json_column(&row[0], "item_extensions.data")?;
    let state = core_itemextensions_rs_read_jira_state(&data);
    Ok(state)
}

/// `readJiraState(data).sync`: the stored switch where the payload is a Jira state, on otherwise.
fn core_itemextensions_rs_read_jira_state(data: &Value) -> bool {
    let Some(state) = data.as_object() else {
        return true;
    };
    let nullable_string =
        |key: &str| matches!(state.get(key), None | Some(Value::Null | Value::String(_)));
    let flag = |key: &str| matches!(state.get(key), None | Some(Value::Bool(_)));
    if !(nullable_string("key") && nullable_string("id") && flag("sync") && flag("pullPending")) {
        return true;
    }
    state.get("sync").and_then(Value::as_bool).unwrap_or(true)
}

/// The row a creation writes, once judged: the item's columns, its Jira state and its git state.
fn insert_item(
    transaction: &Connection,
    ids: &dyn Ids,
    id: &str,
    now: i64,
    input: &Value,
    item_type: &ItemType,
) -> rusqlite::Result<()> {
    let workspace = nullish(input, "workspaceId")
        .cloned()
        .unwrap_or(Value::Null);
    let project = nullish(input, "projectId").cloned().unwrap_or(Value::Null);
    let parent = nullish(input, "parentId").cloned().unwrap_or(Value::Null);
    let prefix = key_prefix_for(transaction, &workspace, &project)?;
    let key = mint_key(transaction, &prefix)?;
    let jira_key = nullish(input, "jiraKey").cloned().unwrap_or(Value::Null);
    let sync = match field(input, "jiraSync") {
        Some(Value::Bool(sync)) => *sync,
        _ if parent.is_null() => true,
        _ => parent_sync(transaction, &parent)?,
    };
    let pipeline = pipeline_of(transaction, input)?;
    let step = field(input, "stepId").cloned().unwrap_or(Value::Null);
    let version = match (pipeline.as_str(), step.as_str()) {
        (None, _) => Value::Null,
        (Some(pipeline_id), Some(step_id)) => crate::core::jobs::versions::version_for_arrival(
            transaction,
            ids,
            now,
            pipeline_id,
            step_id,
        )?
        .map_or(Value::Null, |version| js(&version.id)),
        (Some(_), None) => {
            return Err(refuse(
                "createItem: an item on a pipeline with no step is not ported (W7c); every door here files a story on a step or a container on neither",
            ));
        }
    };
    let assignee = assignee_on_arrival(transaction, &step)?;
    let created_by = match field(input, "createdBy") {
        None => json!(LOCAL_PERSON_ID),
        Some(who) => who.clone(),
    };
    transaction.execute(
        "INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, body, spec, pipeline_id, step_id, \
         pipeline_version_id, priority, preview_at, trial_at, created_by, assignee_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)",
        rusqlite::params_from_iter([
            bound(id),
            Sql::Text(key),
            bind(&item_type.id),
            bind(&parent),
            bind(&workspace),
            bind(&project),
            bind(field(input, "title").unwrap_or(&Value::Null)),
            bind(nullish(input, "body").unwrap_or(&Value::Null)),
            json_text(nullish(input, "spec").unwrap_or(&Value::Null)),
            bind(&pipeline),
            bind(&step),
            bind(&version),
            bind(nullish(input, "priority").unwrap_or(&json!(0))),
            bind(nullish(input, "previewAt").unwrap_or(&Value::Null)),
            bind(nullish(input, "trialAt").unwrap_or(&Value::Null)),
            bind(&created_by),
            bind(&assignee),
            Sql::Integer(now),
        ]),
    )?;
    // `setJiraState`: a row only for a state that says something.
    let pull_pending = !jira_key.is_null() && sync;
    let jira_id = nullish(input, "jiraId").cloned().unwrap_or(Value::Null);
    if !(jira_key.is_null() && jira_id.is_null() && sync && !pull_pending) {
        let jira =
            json!({ "key": jira_key, "id": jira_id, "sync": sync, "pullPending": pull_pending });
        write_extension(transaction, id, "jira", &jira, now)?;
    }
    // `setGitState`, the same.
    let git =
        crate::core::jobs::branch::git_extension_row(nullish(input, "git").unwrap_or(&json!({})));
    if !is_default_git_state(&git) {
        write_extension(transaction, id, "git", &git, now)?;
    }
    Ok(())
}

/// `isDefaultGitState(state)`: nothing git-shaped has happened to the item.
fn is_default_git_state(state: &Value) -> bool {
    let empty = |key: &str| field(state, key).is_none_or(Value::is_null);
    let off = |key: &str| field(state, key) != Some(&Value::Bool(true));
    [
        "branch",
        "pullRequest",
        "baseBranch",
        "attachedAt",
        "reference",
        "reviewers",
        "stackedOn",
        "pushedHead",
    ]
    .into_iter()
    .all(empty)
        && off("namedBranch")
        && off("restacked")
}

/// `setItemExtension(db, itemId, extension, data)` for a state worth a row.
fn write_extension(
    transaction: &Connection,
    id: &str,
    extension: &str,
    data: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (item_id, extension) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        rusqlite::params_from_iter([bound(id), bound(extension), json_text(data), Sql::Integer(now)]),
    )?;
    Ok(())
}

/// One item judged and ready to write: the input, and the type it resolved to.
pub struct Judged {
    pub input: Value,
    pub item_type: ItemType,
}

/// `createItem`'s judgement: the type, then the entry rules — the refusal, or what to write.
pub fn judge_creation(store: &Store, input: &Value) -> Outcome<Result<Judged, String>> {
    let project = nullish(input, "projectId").cloned().unwrap_or(Value::Null);
    let item_type = match resolve_type(
        store,
        &project,
        field(input, "type").unwrap_or(&Value::Null),
    )? {
        Ok(found) => found,
        Err(problem) => return Ok(Err(problem)),
    };
    if let Some(problem) = creation_refusal(store, input, &item_type)? {
        return Ok(Err(problem));
    }
    Ok(Ok(Judged {
        input: input.clone(),
        item_type,
    }))
}

/// Writes judged items in one transaction, minting each one's id, then whatever `after` writes
/// with their ids in the same transaction; all of it, or none.
pub fn write_items<T>(
    store: &Store,
    judged: &[Judged],
    after: impl FnOnce(&rusqlite::Connection, &[String]) -> rusqlite::Result<T>,
) -> Outcome<(Vec<String>, T)> {
    let now = store.now();
    let lent = Lent(Mutex::new(None));
    store.write(|transaction| {
        let mut ids = Vec::with_capacity(judged.len());
        for one in judged {
            let id = store.new_id();
            if let Ok(mut slot) = lent.0.lock() {
                *slot = Some(store.new_id());
            }
            insert_item(transaction, &lent, &id, now, &one.input, &one.item_type)?;
            ids.push(id);
        }
        let more = after(transaction, &ids)?;
        Ok((ids, more))
    })
}

/// `createItem(db, input)`: the item, or the sentence refusing it (`problem`).
pub fn create_item(store: &Store, input: &Value) -> Outcome<Result<Value, String>> {
    let judged = match judge_creation(store, input)? {
        Ok(judged) => judged,
        Err(problem) => return Ok(Err(problem)),
    };
    let (ids, ()) = write_items(store, std::slice::from_ref(&judged), |_, _| Ok(()))?;
    let id = ids.first().cloned().unwrap_or_default();
    store
        .read(|connection| item_on(connection, &id))?
        .map(Ok)
        .ok_or_else(|| thrown(format!("createItem: item {id} vanished")))
}
