//! The assistant's room (`roles/assist.ts`): which conversation a person gets, when one goes
//! stale, the boards its exchanges were started from, and which of its comments are an assist
//! turn's cards.
//!
//! A chat is an item on the off-board `assist` step. Opening, starting, clearing and resuming one
//! are writes through the store's connection in one transaction each, as the TypeScript's
//! `db.transaction` makes them; nothing here moves an item between steps (invariant 1: a chat is
//! created on its step and only ever archived or restored there) and nothing deletes one (a stale
//! chat is archived, invariant 3). Which chat is on show and the order of the open ones are two
//! settings, `assist.shownConversationId` and `assist.openOrder`.
//!
//! What is not here yet, and why, is in the W7c note of `ported.rolesAssist.test.ts`: the reply an
//! assist turn posts (`postAssistReply`) and every card read through `AssistOutputSchema`, which
//! has no gated port.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::core::store::sql::{all, bound, first, json_column, json_text};
use crate::core::store::{Outcome, Store, Thrown, items, refuse, runs};
use crate::ported::js::utf16_cmp;

use super::conversation_thread::{ConversationThread, run_of};
use super::prompts::{ASSIST_ACTION, ASSIST_STEP};
use super::proposal::PROPOSAL_KIND;
use super::{field, template, text};

/// `ASSIST_KEY_PREFIX`: `ASK-3` rather than `EO-53`.
pub const ASSIST_KEY_PREFIX: &str = "ASK";
/// `ASSIST_EXPIRY_DAYS_KEY`.
pub const ASSIST_EXPIRY_DAYS_KEY: &str = "engine.assistExpiryDays";
/// `DEFAULT_ASSIST_EXPIRY_DAYS`.
pub const DEFAULT_ASSIST_EXPIRY_DAYS: f64 = 3.0;
/// `SHOWN_ASSIST_KEY`.
pub const SHOWN_ASSIST_KEY: &str = "assist.shownConversationId";
/// `ASSIST_ORDER_KEY`.
pub const ASSIST_ORDER_KEY: &str = "assist.openOrder";
/// `EMPTY_ASSIST_TITLE`.
pub const EMPTY_ASSIST_TITLE: &str = "Assistant";

/// `SPEC_KEY` (`ASSIST_SETTINGS_KEY`): the room's own object in `items.spec`.
const SPEC_KEY: &str = "assist";
const BOARDS_FIELD: &str = "boards";
const RESUMED_FIELD: &str = "resumedAt";
const MS_PER_DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const TITLE_LENGTH: usize = 80;
/// The seeded pipeline the off-board conversation steps belong to (migration 0064).
const DISCUSSIONS_PIPELINE: &str = "discussions";
/// `SCENARIO_ACTION`, `SCENARIO_SETTINGS_KEY` (`conversationSteps.ts`).
const SCENARIO_ACTION: &str = "scenario";
const SCENARIO_SETTINGS_KEY: &str = "scenario";

type Read<T> = rusqlite::Result<T>;

fn number_of(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(f64::NAN)
}

fn id_of(item: &Value) -> String {
    template(field(item, "id"))
}

/// `item.projectId`, `None` for `null`.
fn project_of(item: &Value) -> Option<String> {
    match field(item, "projectId") {
        None | Some(Value::Null) => None,
        project => Some(template(project)),
    }
}

/// `{ ...value }`: an object's own enumerable properties, which for a string or an array are its
/// indices, and for anything else none.
fn spread(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(object)) => object.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        Some(Value::String(text)) => text
            .encode_utf16()
            .enumerate()
            .map(|(index, unit)| {
                (
                    index.to_string(),
                    Value::String(String::from_utf16_lossy(&[unit])),
                )
            })
            .collect(),
        _ => Map::new(),
    }
}

/// `scopeOf(conversation)`: the object a room keeps under its key in `items.spec`, or an empty one.
fn scope_of(conversation: &Value, key: &str) -> Map<String, Value> {
    match field(conversation, "spec").and_then(|spec| field(spec, key)) {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

// ── Reads on the connection ─────────────────────────────────────────

/// `getSetting(db, key, fallback)`: the stored value, or `None` where there is no row.
fn setting(connection: &Connection, key: &str) -> Read<Option<Value>> {
    first(
        connection,
        "SELECT value FROM app_settings WHERE app_settings.key = ?1",
        &[bound(key)],
    )?
    .map(|row| json_column(&row[0], "app_settings.value"))
    .transpose()
}

/// `setSetting(db, key, value)`.
fn set_setting(connection: &Connection, now: i64, key: &str, value: &Value) -> Read<()> {
    // A `{ mode: "json" }` column: `null` is bound as NULL, which the column refuses.
    let text = json_text(value);
    connection.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        rusqlite::params![key, text, now],
    )?;
    Ok(())
}

fn get_item(connection: &Connection, id: &str) -> Read<Option<Value>> {
    items::get_item(connection, id)
}

/// `listItemsOnStepIncludingArchived(db, stepId)`.
fn items_on_step(connection: &Connection, step_id: &str) -> Read<Vec<Value>> {
    let mut found = Vec::new();
    for row in all(
        connection,
        "SELECT id FROM items WHERE items.step_id = ?1",
        &[bound(step_id)],
    )? {
        if let Sql::Text(id) = &row[0]
            && let Some(item) = get_item(connection, id)?
        {
            found.push(item);
        }
    }
    Ok(found)
}

/// `itemsOnArchivedProjects(db)`.
fn items_on_archived_projects(connection: &Connection) -> Read<HashSet<String>> {
    Ok(all(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE projects.archived_at IS NOT NULL",
        &[],
    )?
    .into_iter()
    .filter_map(|row| match &row[0] {
        Sql::Text(id) => Some(id.clone()),
        _ => None,
    })
    .collect())
}

/// `archivedProjectOf(db, itemId)?.name`: the archived project an item is on, by name.
fn archived_project_of(connection: &Connection, item_id: &str) -> Read<Option<Value>> {
    Ok(first(
        connection,
        "SELECT projects.name FROM items INNER JOIN projects ON projects.id = items.project_id \
         WHERE items.id = ?1 AND projects.archived_at IS NOT NULL",
        &[bound(item_id)],
    )?
    .map(|row| crate::core::store::sql::js(&row[0])))
}

/// `listProjects(db)[0]?.id ?? null`: the first project made.
fn first_project_id(connection: &Connection) -> Read<Option<String>> {
    Ok(first(
        connection,
        "SELECT id FROM projects ORDER BY projects.created_at ASC",
        &[],
    )?
    .and_then(|row| match &row[0] {
        Sql::Text(id) => Some(id.clone()),
        _ => None,
    }))
}

/// `listCommentsForItem(db, itemId).length`.
fn comment_count(connection: &Connection, item_id: &str) -> Read<i64> {
    connection.query_row(
        "SELECT count(*) FROM comments WHERE comments.item_id = ?1",
        [item_id],
        |row| row.get(0),
    )
}

/// `lastCommentAtByItem(db, ids).get(id)`: an item's newest comment's stamp.
fn last_comment_at(connection: &Connection, item_id: &str) -> Read<Option<f64>> {
    Ok(first(
        connection,
        "SELECT max(created_at) FROM comments WHERE comments.item_id = ?1",
        &[bound(item_id)],
    )?
    .and_then(|row| match row[0] {
        Sql::Integer(at) => Some(at as f64),
        Sql::Real(at) => Some(at),
        _ => None,
    }))
}

/// A comment as a thread's opening reads it: who wrote it, under what, and what it said.
struct Opening {
    author_type: Option<String>,
    parent_id: Sql,
    body: String,
}

/// `threadOpening(db, itemId)`: its first comment, and the first a person posted at its top level.
fn thread_opening(
    connection: &Connection,
    item_id: &str,
) -> Read<(Option<Opening>, Option<Opening>)> {
    let opening = |row: Vec<Sql>| Opening {
        author_type: crate::core::store::sql::text(&row[0]),
        parent_id: row[1].clone(),
        body: crate::core::store::sql::text(&row[2]).unwrap_or_default(),
    };
    let first_comment = first(
        connection,
        "SELECT author_type, parent_id, body FROM comments WHERE comments.item_id = ?1 ORDER BY comments.created_at, comments.id LIMIT 1",
        &[bound(item_id)],
    )?
    .map(opening);
    let from_person = match &first_comment {
        Some(found) if found.author_type.as_deref() == Some("human") && found.parent_id == Sql::Null => {
            Some(Opening {
                author_type: found.author_type.clone(),
                parent_id: Sql::Null,
                body: found.body.clone(),
            })
        }
        _ => first(
            connection,
            "SELECT author_type, parent_id, body FROM comments WHERE comments.item_id = ?1 AND comments.author_type = 'human' \
             AND comments.parent_id IS NULL ORDER BY comments.created_at, comments.id LIMIT 1",
            &[bound(item_id)],
        )?
        .map(opening),
    };
    Ok((first_comment, from_person))
}

/// `setItemArchived(db, id, archivedAt)`.
fn set_item_archived(connection: &Connection, id: &str, archived_at: Option<i64>) -> Read<()> {
    connection.execute(
        "UPDATE items SET archived_at = ?1 WHERE id = ?2",
        rusqlite::params![archived_at, id],
    )?;
    Ok(())
}

/// `updateItem(db, id, { spec })`: the spec and `updatedAt` written, and the row as it now is.
fn update_spec(connection: &Connection, now: i64, id: &str, spec: &Value) -> Read<Value> {
    connection.execute(
        "UPDATE items SET spec = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![json_text(spec), now, id],
    )?;
    get_item(connection, id)?.ok_or_else(|| refuse(format!("no item {id} to update")))
}

/// `updateItem(db, id, { spec })` on its own, for a handler that writes a chat's spec itself (W8
/// C8a's `assist:settings`).
pub fn update_item_spec(store: &Store, id: &str, spec: &Value) -> Outcome<Value> {
    let now = store.now();
    store.write(|transaction| update_spec(transaction, now, id, spec))
}

/// `{ ...(current.spec ?? {}), [key]: room }`.
fn spec_with(current: &Value, key: &str, room: Map<String, Value>) -> Value {
    let spec = match field(current, "spec") {
        None | Some(Value::Null) => None,
        spec => spec,
    };
    let mut next = spread(spec);
    next.insert(key.to_owned(), Value::Object(room));
    Value::Object(next)
}

// ── The expiry ──────────────────────────────────────────────────────

fn expiry_days(connection: &Connection) -> Read<f64> {
    Ok(match setting(connection, ASSIST_EXPIRY_DAYS_KEY)? {
        Some(Value::Number(days)) => days
            .as_f64()
            .filter(|days| days.is_finite() && *days > 0.0)
            .unwrap_or(DEFAULT_ASSIST_EXPIRY_DAYS),
        _ => DEFAULT_ASSIST_EXPIRY_DAYS,
    })
}

/// `readAssistExpiryDays(db)`: a positive, finite number of days, else the default.
pub fn read_assist_expiry_days(store: &Store) -> Outcome<f64> {
    store.read(expiry_days)
}

/// `writeAssistExpiryDays(db, days)`: written as given, and answered with what is in force now.
pub fn write_assist_expiry_days(store: &Store, days: &Value) -> Outcome<f64> {
    let now = store.now();
    store.write(|transaction| set_setting(transaction, now, ASSIST_EXPIRY_DAYS_KEY, days))?;
    read_assist_expiry_days(store)
}

// ── The conversation ────────────────────────────────────────────────

/// `uuidv7()` for the writes `createItem` makes through the jobs' ports, minted from the store
/// beforehand in the order the TypeScript mints them (the item's id first).
struct Minted(Mutex<VecDeque<String>>);

impl Ids for Minted {
    fn new_id(&self) -> String {
        self.0
            .lock()
            .ok()
            .and_then(|mut minted| minted.pop_front())
            .unwrap_or_else(crate::core::ids::uuidv7)
    }
}

/// `createItem(db, { type: developerType("feature"), title: "Assistance", stepId: ASSIST_STEP,
/// projectId, keyPrefix: ASSIST_KEY_PREFIX })`, and the throw `openAssistConversation` makes of a
/// refusal.
fn open_conversation(
    store: &Store,
    connection: &Connection,
    project_id: Option<&str>,
) -> Read<Value> {
    use crate::core::jobs::item::{DataRules, NewItem, data_rules, resolve_item_type};
    let ids = Minted(Mutex::new(
        (0..3).map(|_| store.new_id()).collect::<VecDeque<_>>(),
    ));
    let now = store.now();
    let item_type = match resolve_item_type(connection, project_id, "developer:feature")? {
        Ok(found) => found,
        Err(problem) => return Err(refuse(problem)),
    };
    let input = NewItem {
        type_name: "developer:feature".into(),
        title: "Assistance".into(),
        body: None,
        spec: None,
        project_id: project_id.map(str::to_owned),
        workspace_id: None,
        pipeline_id: DISCUSSIONS_PIPELINE.into(),
        step_id: ASSIST_STEP.into(),
        created_by: crate::core::jobs::rows::LOCAL_PERSON_ID.into(),
        git: None,
    };
    // `creationRefusal`: the step's pipeline's entry rules (the discussions pipeline is hidden from
    // every editor, so it has none a person could have written).
    match data_rules(connection, &ids, now, &input, &item_type)? {
        DataRules::Refused(problem) => return Err(refuse(problem)),
        DataRules::Pass {
            rules,
            pipeline_name,
        } => {
            if let Some(arrival) = crate::core::jobs::entry::arrival(
                connection,
                &input,
                &item_type,
                rules,
                pipeline_name,
            )? && let Some(problem) = crate::core::jobs::entry::module_verdict(&arrival, None)
            {
                return Err(refuse(problem));
            }
        }
    }
    let next: i64 = connection.query_row(
        "INSERT INTO key_counters (prefix, next_value) VALUES (?1, 1) \
         ON CONFLICT (prefix) DO UPDATE SET next_value = key_counters.next_value + 1 RETURNING next_value",
        [ASSIST_KEY_PREFIX],
        |row| row.get(0),
    )?;
    let key = format!("{ASSIST_KEY_PREFIX}-{next}");
    let id = ids.new_id();
    let version = crate::core::jobs::versions::version_for_arrival(
        connection,
        &ids,
        now,
        DISCUSSIONS_PIPELINE,
        ASSIST_STEP,
    )?
    .map_or(Sql::Null, |version| version.id);
    let assignee = assignee_on_arrival(connection)?;
    connection.execute(
        "INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, body, spec, pipeline_id, step_id, \
         pipeline_version_id, priority, preview_at, trial_at, created_by, assignee_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, 'Assistance', NULL, NULL, ?5, ?6, ?7, 0, NULL, NULL, ?8, ?9, ?10, ?10)",
        rusqlite::params![
            id,
            key,
            item_type.id,
            project_id,
            DISCUSSIONS_PIPELINE,
            ASSIST_STEP,
            version,
            crate::core::jobs::rows::LOCAL_PERSON_ID,
            assignee,
            now
        ],
    )?;
    get_item(connection, &id)?.ok_or_else(|| refuse(format!("no item {id}")))
}

/// `assigneeOnArrival(db, stepFor(db, ASSIST_STEP))`: the assist step is a person's with no owner,
/// so the local person on a solo installation, else nobody.
fn assignee_on_arrival(connection: &Connection) -> Read<Option<String>> {
    let Some(step) = first(
        connection,
        "SELECT type, owner_person_id, owner_group_id FROM pipeline_steps WHERE id = ?1",
        &[bound(ASSIST_STEP)],
    )?
    else {
        return Ok(None);
    };
    if crate::core::store::sql::text(&step[0]).as_deref() != Some("user") {
        return Ok(None);
    }
    if let Some(person) = crate::core::store::sql::text(&step[1]) {
        return Ok(Some(person));
    }
    if step[2] != Sql::Null {
        return Ok(None);
    }
    let people: i64 = connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))?;
    Ok((people <= 1).then(|| crate::core::jobs::rows::LOCAL_PERSON_ID.to_owned()))
}

/// `openAssistConversation(db, projectId)`: a new chat on the assist step, or the throw a
/// refusal becomes.
pub fn open_assist_conversation(store: &Store, project_id: Option<&str>) -> Outcome<Value> {
    store.write(|transaction| open_conversation(store, transaction, project_id))
}

/// `chatProjectKey(projectId, firstProjectId)`.
fn chat_project_key(project_id: Option<&str>, first: Option<&str>) -> String {
    project_id.or(first).unwrap_or_default().to_owned()
}

/// `assistChatProjectId(db, conversation)`.
pub fn assist_chat_project_id(store: &Store, conversation: &Value) -> Outcome<Option<String>> {
    match project_of(conversation) {
        Some(project) => Ok(Some(project)),
        None => store.read(first_project_id),
    }
}

/// `onProject(db, conversations, projectId)`.
fn on_project(
    connection: &Connection,
    conversations: Vec<Value>,
    project_id: Option<&str>,
) -> Read<Vec<Value>> {
    let first = first_project_id(connection)?;
    let wanted = chat_project_key(project_id, first.as_deref());
    Ok(conversations
        .into_iter()
        .filter(|item| chat_project_key(project_of(item).as_deref(), first.as_deref()) == wanted)
        .collect())
}

/// `liveAssistConversations(db, projectId?)`: newest first; every project's where `projectId` is
/// `undefined` (`None`).
fn live(connection: &Connection, project_id: Option<Option<&str>>) -> Read<Vec<Value>> {
    let shelved = items_on_archived_projects(connection)?;
    let mut found: Vec<Value> = items_on_step(connection, ASSIST_STEP)?
        .into_iter()
        .filter(|item| {
            text(item, "stepId") == Some(ASSIST_STEP)
                && field(item, "archivedAt") == Some(&Value::Null)
                && !shelved.contains(&id_of(item))
        })
        .collect();
    found.sort_by(|a, b| {
        let by_time = number_of(field(b, "createdAt")) - number_of(field(a, "createdAt"));
        if by_time != 0.0 && !by_time.is_nan() {
            return if by_time < 0.0 {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        if utf16_cmp(&id_of(a), &id_of(b)) == std::cmp::Ordering::Less {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Less
        }
    });
    match project_id {
        None => Ok(found),
        Some(project_id) => on_project(connection, found, project_id),
    }
}

/// `liveAssistConversations(db, projectId?)`.
pub fn live_assist_conversations(
    store: &Store,
    project_id: Option<Option<&str>>,
) -> Outcome<Vec<Value>> {
    store.read(|connection| live(connection, project_id))
}

/// `storedShown(db)`: the chat on show by project, and a single id from before EO-765.
fn stored_shown(connection: &Connection) -> Read<(Map<String, Value>, Option<String>)> {
    Ok(match setting(connection, SHOWN_ASSIST_KEY)? {
        Some(Value::String(legacy)) => (Map::new(), Some(legacy)),
        Some(Value::Object(stored)) => (
            stored
                .into_iter()
                .filter(|(_, value)| value.is_string())
                .collect(),
            None,
        ),
        _ => (Map::new(), None),
    })
}

/// `shownAssistConversation(db, projectId)`.
fn shown(connection: &Connection, project_id: Option<&str>) -> Read<Option<Value>> {
    let mut live = live(connection, Some(project_id))?;
    let (by_project, legacy) = stored_shown(connection)?;
    let first = first_project_id(connection)?;
    let stored = by_project
        .get(&chat_project_key(project_id, first.as_deref()))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or(legacy);
    if let Some(stored) = stored
        && let Some(at) = live.iter().position(|item| id_of(item) == stored)
    {
        return Ok(Some(live.swap_remove(at)));
    }
    Ok((!live.is_empty()).then(|| live.swap_remove(0)))
}

/// `shownAssistConversation(db, projectId)`: the chat on show there, however old, or none.
pub fn shown_assist_conversation(
    store: &Store,
    project_id: Option<&str>,
) -> Outcome<Option<Value>> {
    store.read(|connection| shown(connection, project_id))
}

/// `show(db, conversation)`: makes it the chat on show on its project, and nothing else.
fn show(connection: &Connection, now: i64, conversation: Value) -> Read<Value> {
    let first = first_project_id(connection)?;
    let (by_project, legacy) = stored_shown(connection)?;
    let mut next = by_project;
    if let Some(legacy) = legacy
        && let Some(was) = get_item(connection, &legacy)?
    {
        let key = chat_project_key(project_of(&was).as_deref(), first.as_deref());
        if next.get(&key).is_none_or(Value::is_null) {
            next.insert(key, field(&was, "id").cloned().unwrap_or(Value::Null));
        }
    }
    next.insert(
        chat_project_key(project_of(&conversation).as_deref(), first.as_deref()),
        field(&conversation, "id").cloned().unwrap_or(Value::Null),
    );
    set_setting(connection, now, SHOWN_ASSIST_KEY, &Value::Object(next))?;
    Ok(conversation)
}

/// `storedAssistOrder(db)`.
fn stored_order(connection: &Connection) -> Read<Vec<String>> {
    Ok(match setting(connection, ASSIST_ORDER_KEY)? {
        Some(Value::Array(ids)) => ids
            .into_iter()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    })
}

/// `orderedAssistConversations(db, projectId)`: the ones with no place newest first, then the
/// placed ones in their places.
fn ordered(connection: &Connection, project_id: Option<&str>) -> Read<Vec<Value>> {
    let live = live(connection, Some(project_id))?;
    let mut place = HashMap::new();
    for (index, id) in stored_order(connection)?.into_iter().enumerate() {
        place.insert(id, index);
    }
    let (mut placed, mut unplaced): (Vec<Value>, Vec<Value>) = live
        .into_iter()
        .partition(|item| place.contains_key(&id_of(item)));
    placed.sort_by_key(|item| place.get(&id_of(item)).copied().unwrap_or(usize::MAX));
    unplaced.extend(placed);
    Ok(unplaced)
}

/// `orderedAssistConversations(db, projectId)`.
pub fn ordered_assist_conversations(
    store: &Store,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    store.read(|connection| ordered(connection, project_id))
}

/// `arrangeAssistConversations(db, projectId, arrange)`: the open chats stored as `arrange`
/// leaves them, every other slot kept.
fn arrange(
    connection: &Connection,
    now: i64,
    project_id: Option<&str>,
    arrange: impl FnOnce(Vec<String>) -> Vec<String>,
) -> Read<()> {
    let open: Vec<String> = ordered(connection, project_id)?.iter().map(id_of).collect();
    let is_open: HashSet<&String> = open.iter().collect();
    let kept: HashSet<String> = items_on_step(connection, ASSIST_STEP)?
        .iter()
        .filter(|item| {
            text(item, "stepId") == Some(ASSIST_STEP)
                && field(item, "archivedAt") == Some(&Value::Null)
        })
        .map(id_of)
        .collect();
    let stored = stored_order(connection)?;
    let slots: Vec<String> = open
        .iter()
        .filter(|id| !stored.contains(id))
        .cloned()
        .chain(stored.iter().filter(|id| kept.contains(*id)).cloned())
        .collect();
    let next = arrange(open.clone());
    let mut taken = 0;
    let written: Vec<Value> = slots
        .into_iter()
        .map(|id| {
            if is_open.contains(&id) {
                let placed = next
                    .get(taken)
                    .map_or(Value::Null, |id| Value::String(id.clone()));
                taken += 1;
                placed
            } else {
                Value::String(id)
            }
        })
        .collect();
    set_setting(connection, now, ASSIST_ORDER_KEY, &Value::Array(written))
}

/// `reorderAssistConversation(db, conversationId, index)`: `{ problem }`.
pub fn reorder_assist_conversation(
    store: &Store,
    conversation_id: &str,
    index: f64,
) -> Outcome<Value> {
    let target = store
        .read(|connection| live(connection, None))?
        .into_iter()
        .find(|item| id_of(item) == conversation_id);
    let Some(target) = target else {
        return Ok(json!({ "problem": "That chat is not open any more, so it was not moved." }));
    };
    let now = store.now();
    let project = project_of(&target);
    store.write(|transaction| {
        arrange(transaction, now, project.as_deref(), |ids| {
            let mut rest: Vec<String> =
                ids.into_iter().filter(|id| id != conversation_id).collect();
            let at = index.trunc().min(rest.len() as f64).max(0.0);
            let at = if at.is_nan() { 0 } else { at as usize };
            rest.insert(at, conversation_id.to_owned());
            rest
        })
    })?;
    Ok(json!({ "problem": null }))
}

/// `showEmptyAssistConversation(db, projectId)`: an empty live chat on the project, shown, or a
/// new one.
fn show_empty(
    store: &Store,
    connection: &Connection,
    now: i64,
    project_id: Option<&str>,
) -> Read<Value> {
    let mut empty = None;
    for item in live(connection, Some(project_id))? {
        if comment_count(connection, &id_of(&item))? == 0 {
            empty = Some(item);
            break;
        }
    }
    let conversation = match empty {
        Some(found) => found,
        None => open_conversation(store, connection, project_id)?,
    };
    show(connection, now, conversation)
}

/// `isEmptyChatOn(db, conversation, projectId)`.
fn is_empty_chat_on(
    connection: &Connection,
    conversation: &Value,
    project_id: Option<&str>,
) -> Read<bool> {
    Ok(
        on_project(connection, vec![conversation.clone()], project_id)?.len() == 1
            && comment_count(connection, &id_of(conversation))? == 0,
    )
}

/// `resumedAt(conversation)`.
fn resumed_at(conversation: &Value) -> f64 {
    match scope_of(conversation, SPEC_KEY).get(RESUMED_FIELD) {
        Some(Value::Number(at)) => at.as_f64().filter(|at| at.is_finite()).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// `lastSpokeAtEach(db, conversations)` for one: `max(createdAt, newest ?? 0, resumedAt)`.
fn last_spoke(connection: &Connection, conversation: &Value) -> Read<f64> {
    let newest = last_comment_at(connection, &id_of(conversation))?.unwrap_or(0.0);
    let created = number_of(field(conversation, "createdAt"));
    let resumed = resumed_at(conversation);
    // `Math.max`: NaN wins.
    Ok([created, newest, resumed]
        .into_iter()
        .fold(f64::NEG_INFINITY, |held, x| {
            if held.is_nan() || x.is_nan() {
                f64::NAN
            } else {
                held.max(x)
            }
        }))
}

/// `OpenedAssistRoom` as JSON.
fn opened(conversation: Value, resumed: bool, expired: Option<Value>, swept: usize) -> Value {
    let mut room = Map::new();
    room.insert("conversation".into(), conversation);
    room.insert("resumed".into(), Value::Bool(resumed));
    if let Some(expired) = expired {
        room.insert("expired".into(), expired);
    }
    if swept > 0 {
        room.insert("swept".into(), json!(swept));
    }
    Value::Object(room)
}

/// `openAssistRoom(db, projectId)`: the chat on show, unless it went stale; every stale chat of
/// every project archived in the same write that shows a fresh one.
pub fn open_assist_room(store: &Store, project_id: Option<&str>) -> Outcome<Value> {
    let now = store.now();
    let (shown, stale) = store.read(|connection| {
        let allowed = expiry_days(connection)? * MS_PER_DAY;
        let shown = shown(connection, project_id)?;
        let mut stale = Vec::new();
        for conversation in live(connection, None)? {
            if now as f64 - last_spoke(connection, &conversation)? > allowed {
                stale.push(conversation);
            }
        }
        Ok((shown, stale))
    })?;
    if let Some(shown) = &shown
        && stale.is_empty()
    {
        return Ok(opened(shown.clone(), true, None, 0));
    }
    store.write(|transaction| {
        for conversation in &stale {
            set_item_archived(transaction, &id_of(conversation), Some(now))?;
        }
        if let Some(shown) = &shown
            && !stale
                .iter()
                .any(|conversation| id_of(conversation) == id_of(shown))
        {
            return Ok(opened(shown.clone(), true, None, stale.len()));
        }
        let conversation = show_empty(store, transaction, now, project_id)?;
        let expired = match &shown {
            None => None,
            Some(shown) => {
                Some(get_item(transaction, &id_of(shown))?.unwrap_or_else(|| shown.clone()))
            }
        };
        Ok(opened(conversation, false, expired, stale.len()))
    })
}

/// `newAssistRoom(db, projectId)`: an empty chat on show, and nothing put away.
pub fn new_assist_room(store: &Store, project_id: Option<&str>) -> Outcome<Value> {
    let room = open_assist_room(store, project_id)?;
    let conversation = field(&room, "conversation").cloned().unwrap_or(Value::Null);
    if store.read(|connection| is_empty_chat_on(connection, &conversation, project_id))? {
        return Ok(room);
    }
    let now = store.now();
    let conversation =
        store.write(|transaction| show_empty(store, transaction, now, project_id))?;
    Ok(opened(conversation, false, None, 0))
}

/// `clearAssistRoom(db, projectId)`: the chat on show archived, and an empty one shown.
pub fn clear_assist_room(store: &Store, project_id: Option<&str>) -> Outcome<Value> {
    let now = store.now();
    let shown = store.read(|connection| shown(connection, project_id))?;
    let Some(shown) = shown else {
        let conversation =
            store.write(|transaction| show_empty(store, transaction, now, project_id))?;
        return Ok(opened(conversation, false, None, 0));
    };
    if store.read(|connection| comment_count(connection, &id_of(&shown)))? == 0 {
        let conversation = store.write(|transaction| show(transaction, now, shown))?;
        return Ok(opened(conversation, true, None, 0));
    }
    store.write(|transaction| {
        set_item_archived(transaction, &id_of(&shown), Some(now))?;
        let conversation = show_empty(store, transaction, now, project_id)?;
        let expired = get_item(transaction, &id_of(&shown))?.unwrap_or_else(|| shown.clone());
        Ok(opened(conversation, false, Some(expired), 0))
    })
}

/// `freshAssistRoom(db, projectId)`: an empty chat on show.
pub fn fresh_assist_room(store: &Store, project_id: Option<&str>) -> Outcome<Value> {
    let now = store.now();
    store.write(|transaction| show_empty(store, transaction, now, project_id))
}

/// `line.length > TITLE_LENGTH ? `${line.slice(0, TITLE_LENGTH - 1).trimEnd()}…` : line`, counted
/// in UTF-16 code units as JavaScript counts them.
fn title_of(body: &str) -> String {
    let line = body
        .split('\n')
        .find(|candidate| !crate::ported::js_trim(candidate).is_empty())
        .map(crate::ported::js_trim)
        .unwrap_or_default();
    if line.is_empty() {
        return "Attachments".into();
    }
    let units: Vec<u16> = line.encode_utf16().collect();
    if units.len() <= TITLE_LENGTH {
        return line.to_owned();
    }
    let cut = String::from_utf16_lossy(&units[..TITLE_LENGTH - 1]);
    format!("{}…", cut.trim_end_matches(crate::ported::is_js_space))
}

/// `listAssistThreads(db, projectId)`: the open chats in their places, then every put-away one
/// somebody said something in, most recently active first.
pub fn list_assist_threads(store: &Store, project_id: Option<&str>) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let shelved = items_on_archived_projects(connection)?;
        let shown_id = shown(connection, project_id)?.map(|item| id_of(&item));
        let place: HashMap<String, usize> = ordered(connection, project_id)?
            .iter()
            .enumerate()
            .map(|(index, item)| (id_of(item), index))
            .collect();
        let conversations = on_project(
            connection,
            items_on_step(connection, ASSIST_STEP)?
                .into_iter()
                .filter(|item| {
                    text(item, "stepId") == Some(ASSIST_STEP) && !shelved.contains(&id_of(item))
                })
                .collect(),
            project_id,
        )?;
        let mut threads = Vec::new();
        for conversation in conversations {
            let id = id_of(&conversation);
            let is_shown = shown_id.as_deref() == Some(id.as_str());
            let last_activity_at = last_spoke(connection, &conversation)?;
            let (opening, from_person) = thread_opening(connection, &id)?;
            let opener = opening.filter(|first| {
                first.author_type.as_deref() == Some("engine") && first.parent_id == Sql::Null
            });
            let title = match from_person.or(opener) {
                Some(first) => title_of(&first.body),
                None if field(&conversation, "archivedAt") == Some(&Value::Null) => {
                    EMPTY_ASSIST_TITLE.into()
                }
                None => continue,
            };
            threads.push((
                place.get(&id).copied(),
                last_activity_at,
                id,
                json!({
                    "conversation": conversation,
                    "title": title,
                    "lastActivityAt": crate::ported::js::number(last_activity_at),
                    "shown": is_shown,
                }),
            ));
        }
        threads.sort_by(|(ours, a_at, a_id, _), (theirs, b_at, b_id, _)| {
            use std::cmp::Ordering;
            if ours.is_some() || theirs.is_some() {
                return ours
                    .unwrap_or(usize::MAX)
                    .cmp(&theirs.unwrap_or(usize::MAX));
            }
            let by_time = b_at - a_at;
            if by_time != 0.0 && !by_time.is_nan() {
                return if by_time < 0.0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if utf16_cmp(a_id, b_id) == Ordering::Less {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        });
        Ok(threads
            .into_iter()
            .map(|(_, _, _, thread)| thread)
            .collect())
    })
}

/// `resumeAssistRoom(db, conversationId)`: the chat shown, made live again where it was put away,
/// with being picked up counted as its last word; or `{ problem }`.
pub fn resume_assist_room(store: &Store, conversation_id: &str) -> Outcome<Value> {
    let now = store.now();
    let found = store.read(|connection| {
        let Some(target) = get_item(connection, conversation_id)? else {
            return Ok(Err(None));
        };
        if text(&target, "stepId") != Some(ASSIST_STEP) {
            return Ok(Err(None));
        }
        if let Some(name) = archived_project_of(connection, &id_of(&target))? {
            return Ok(Err(Some(name)));
        }
        let live_and_shown = field(&target, "archivedAt") == Some(&Value::Null)
            && shown(connection, project_of(&target).as_deref())?
                .is_some_and(|shown| id_of(&shown) == id_of(&target));
        Ok(Ok((target, live_and_shown)))
    })?;
    let (target, live_and_shown) = match found {
        Err(None) => {
            return Ok(
                json!({ "problem": "That is not one of your conversations with the assistant." }),
            );
        }
        Err(Some(name)) => {
            return Ok(json!({
                "problem": format!(
                    "That conversation is on {}, which is archived. Restore the project to go back to it.",
                    template(Some(&name))
                )
            }));
        }
        Ok(found) => found,
    };
    if live_and_shown {
        let conversation = store.write(|transaction| show(transaction, now, target))?;
        return Ok(opened(conversation, true, None, 0));
    }
    store.write(|transaction| {
        let id = id_of(&target);
        if field(&target, "archivedAt") != Some(&Value::Null) {
            set_item_archived(transaction, &id, None)?;
            arrange(transaction, now, project_of(&target).as_deref(), |ids| {
                let mut ids: Vec<String> = ids.into_iter().filter(|open| *open != id).collect();
                ids.push(id.clone());
                ids
            })?;
        }
        let current = get_item(transaction, &id)?
            .ok_or_else(|| refuse("Cannot read properties of undefined (reading 'id')"))?;
        let mut room = scope_of(&current, SPEC_KEY);
        room.insert(RESUMED_FIELD.into(), json!(now));
        let resumed = update_spec(transaction, now, &id, &spec_with(&current, SPEC_KEY, room))?;
        Ok(opened(show(transaction, now, resumed)?, true, None, 0))
    })
}

// ── Boards ──────────────────────────────────────────────────────────

/// `assistBoards(conversation)`: the boards recorded on it, oldest first, ignoring anything that
/// is not one.
pub fn assist_boards(conversation: &Value) -> Vec<Value> {
    let Some(Value::Array(stored)) = scope_of(conversation, SPEC_KEY).get(BOARDS_FIELD).cloned()
    else {
        return Vec::new();
    };
    stored
        .iter()
        .filter_map(|entry| {
            let from = text(entry, "from").filter(|from| !from.is_empty())?;
            let pipeline_id = text(entry, "pipelineId").filter(|id| !id.is_empty());
            Some(json!({ "from": from, "pipelineId": pipeline_id }))
        })
        .collect()
}

/// `recordAssistBoard(db, conversation, from, pipelineId)`: the board a message was sent from,
/// verified, pinned to that message on the row as it stands.
pub fn record_assist_board(
    store: &Store,
    conversation: &Value,
    from: &str,
    pipeline_id: Option<&str>,
) -> Outcome<Value> {
    let now = store.now();
    store.write(|transaction| {
        let current =
            get_item(transaction, &id_of(conversation))?.unwrap_or_else(|| conversation.clone());
        let resolved = match pipeline_id {
            Some(pipeline_id)
                if first(
                    transaction,
                    "SELECT id FROM pipelines WHERE pipelines.id = ?1",
                    &[bound(pipeline_id)],
                )?
                .is_some() =>
            {
                Value::String(pipeline_id.to_owned())
            }
            _ => Value::Null,
        };
        let mut boards: Vec<Value> = assist_boards(&current)
            .into_iter()
            .filter(|board| text(board, "from") != Some(from))
            .collect();
        boards.push(json!({ "from": from, "pipelineId": resolved }));
        boards.sort_by(|a, b| {
            utf16_cmp(
                text(a, "from").unwrap_or_default(),
                text(b, "from").unwrap_or_default(),
            )
        });
        // `onlyWhereItChanged`: an entry that says what the one before it says is dropped.
        let mut kept: Vec<Value> = Vec::with_capacity(boards.len());
        for (index, board) in boards.iter().enumerate() {
            if index == 0 || field(board, "pipelineId") != field(&boards[index - 1], "pipelineId") {
                kept.push(board.clone());
            }
        }
        let mut room = scope_of(&current, SPEC_KEY);
        room.insert(BOARDS_FIELD.into(), Value::Array(kept));
        update_spec(
            transaction,
            now,
            &id_of(&current),
            &spec_with(&current, SPEC_KEY, room),
        )
    })
}

/// `assistBoardFor(db, conversation, runId)`: the board the entry standing at the run's
/// initiating comment names, or `None`.
pub fn assist_board_for(
    store: &Store,
    conversation: &Value,
    run_id: Option<&str>,
) -> Outcome<Option<String>> {
    let initiation = match run_id {
        None => None,
        Some(run_id) => runs::get_run(store, run_id)?
            .as_ref()
            .and_then(|run| text(run, "initiationId"))
            .map(str::to_owned),
    };
    let Some(initiation) = initiation else {
        return Ok(None);
    };
    Ok(assist_boards(conversation)
        .iter()
        .rfind(|board| {
            utf16_cmp(text(board, "from").unwrap_or_default(), &initiation)
                != std::cmp::Ordering::Greater
        })
        .and_then(|board| text(board, "pipelineId").map(str::to_owned)))
}

// ── What the agent said ─────────────────────────────────────────────

/// `isAssistProposal(db, comment, thread?)`: a decision an `assist` run posted.
pub fn is_assist_proposal(
    store: &Store,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<bool> {
    if text(comment, "kind") != Some(PROPOSAL_KIND) {
        return Ok(false);
    }
    let run_id = match field(comment, "runId") {
        None | Some(Value::Null) => return Ok(false),
        run_id => template(run_id),
    };
    Ok(run_of(store, Some(&run_id), thread)?
        .as_ref()
        .and_then(|run| text(run, "action"))
        == Some(ASSIST_ACTION))
}

/// `draftsOf(output)`: `draft`, then each of its `alternatives`.
pub fn drafts_of(output: &Value) -> Vec<Value> {
    let Some(draft) = field(output, "draft") else {
        return Vec::new();
    };
    let mut drafts = vec![draft.clone()];
    if let Some(Value::Array(alternatives)) = field(output, "alternatives") {
        drafts.extend(alternatives.iter().cloned());
    }
    drafts
}

/// `scenarioTurnOn(db, moduleId, "running")`: a scenario turn about this module is running.
fn scenario_turn_running(store: &Store, module_id: &str) -> Outcome<bool> {
    let active = runs::list_active_runs(store)?;
    for run in active.as_array().into_iter().flatten() {
        if text(run, "action") != Some(SCENARIO_ACTION) || text(run, "status") != Some("running") {
            continue;
        }
        let item_id = template(field(run, "itemId"));
        let Some(conversation) = store.read(|connection| get_item(connection, &item_id))? else {
            continue;
        };
        if text(
            &Value::Object(scope_of(&conversation, SCENARIO_SETTINGS_KEY)),
            "moduleId",
        )
        .is_some_and(|id| !id.is_empty() && id == module_id)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `approvedModuleTestWriteRefusal(db, tool, args)` (EO-499): why `eo_admin` refuses this
/// test-case write on an approved module, or `None` to let it through.
pub fn approved_module_test_write_refusal(
    store: &Store,
    tool: &str,
    args: &Value,
) -> Outcome<Option<String>> {
    if tool != "module_test_save" && tool != "module_test_delete" {
        return Ok(None);
    }
    let mut module_id = field(args, "moduleId").cloned();
    if tool == "module_test_delete" {
        module_id = match text(args, "id").filter(|id| !id.is_empty()) {
            None => None,
            Some(case_id) => store.read(|connection| {
                first(
                    connection,
                    "SELECT module_id FROM module_tests WHERE module_tests.id = ?1",
                    &[bound(case_id)],
                )
                .map(|row| row.map(|row| crate::core::store::sql::js(&row[0])))
            })?,
        };
    }
    let Some(Value::String(module_id)) =
        module_id.filter(|id| id.as_str().is_some_and(|id| !id.is_empty()))
    else {
        return Ok(None);
    };
    let module = store.read(|connection| {
        first(
            connection,
            "SELECT id, name, archived_at, approved_at FROM modules WHERE modules.id = ?1",
            &[bound(&module_id)],
        )
    })?;
    let Some(module) = module else {
        return Ok(None);
    };
    if module[2] != Sql::Null || module[3] == Sql::Null {
        return Ok(None);
    }
    let id = crate::core::store::sql::text(&module[0]).unwrap_or_default();
    let name = template(Some(&crate::core::store::sql::js(&module[1])));
    if scenario_turn_running(store, &id)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "EO refused {tool}: {name} is approved, and any change to an approved module's test cases withdraws its approval, \
         so in this chat it is made on a card the person applies, not written directly. Nothing has been written. \
         Return the change as `change` instead — `moduleId` \"{id}\", its code exactly as it is saved, the cases to add or replace in \
         `tests` and the ids of the cases to remove in `removeTests` — and say in your message that applying it withdraws the module's approval \
         and that the card is where it is applied and approved again. \
         Or prepare it with module_change_prepare, change only what it needs with module_change_edit, freeze it with module_change_freeze \
         (the cases in its `tests` and `removeTests`) and name the proposal id it answers with as `changeProposalId`, with `change` null."
    )))
}

/// What a store's read answered, or the TypeScript's throw for an item that is not there.
pub fn conversation(store: &Store, id: &str) -> Outcome<Value> {
    store
        .read(|connection| get_item(connection, id))?
        .ok_or_else(|| Thrown(format!("no item {id}")))
}
