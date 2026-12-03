//! `itemsRepo.ts`'s reads past W7a's `getItem` — by key, a container's children, every item, the
//! held ones — and `itemDepsRepo.ts`'s edges.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::items::get_item;
use crate::core::store::sql::{all, bind, bound, first, js, text as text_of};
use crate::core::store::{Outcome, Store};

use super::{arg, or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getItemByKey" => store.read(|c| get_item_by_key(c, text(args, 0)).map(or_undefined)),
        "listChildItemsIncludingArchived" => store.read(|c| {
            items_where(c, "items.parent_id = ?1", &[bound(text(args, 0))]).map(Value::Array)
        }),
        "listItemsOnStepIncludingArchived" => store.read(|c| {
            items_where(c, "items.step_id = ?1", &[bound(text(args, 0))]).map(Value::Array)
        }),
        "listItemsIncludingArchived" => store.read(|c| {
            match args.first() {
                None => items_where(c, "1 = 1", &[]),
                Some(given) if crate::core::unported::is_undefined(given) => {
                    items_where(c, "1 = 1", &[])
                }
                Some(Value::Null) => items_where(c, "items.workspace_id IS NULL", &[]),
                Some(workspace) => items_where(c, "items.workspace_id = ?1", &[bind(workspace)]),
            }
            .map(Value::Array)
        }),
        "listHeldItemIds" => store.read(|c| {
            ids(
                c,
                "SELECT id FROM items WHERE (items.archived_at IS NULL AND items.held_at IS NOT NULL)",
                &[],
            )
            .map(|ids| json!({ "$set": ids }))
        }),
        "listAllDependencies" => {
            store.read(|c| edges(c, "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps", &[]))
        }
        "listDependents" => store.read(|c| {
            edges(
                c,
                "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps WHERE item_deps.depends_on_id = ?1",
                &[bind(arg(args, 0))],
            )
        }),
        "listDependencies" => store.read(|c| {
            edges(
                c,
                "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps WHERE item_deps.item_id = ?1",
                &[bind(arg(args, 0))],
            )
        }),
        _ => return None,
    })
}

/// `getItemByKey(db, key)`: one item by its human key.
pub fn get_item_by_key(connection: &Connection, key: &str) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.key = ?1"
        ),
        &[bound(key)],
    )?
    else {
        return Ok(None);
    };
    match text_of(&row[0]) {
        Some(id) => get_item(connection, &id),
        None => Ok(None),
    }
}

/// `hydrate(db, selectItems(db).where(condition).all())`: each item as `getItem` reads it, in the
/// order the join answers them.
pub fn items_where(
    connection: &Connection,
    condition: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    // The columns `selectItems` reads, so the join is planned, and answers its rows, as drizzle's.
    let rows = all(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE {condition}"
        ),
        parameters,
    )?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(id) = text_of(&row[0])
            && let Some(item) = get_item(connection, &id)?
        {
            items.push(item);
        }
    }
    Ok(items)
}

/// The first column of each row, once each, as a `Set` holds them.
pub(crate) fn ids(
    connection: &Connection,
    statement: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    let mut found: Vec<Value> = Vec::new();
    for row in all(connection, statement, parameters)? {
        let id = js(&row[0]);
        if !found.contains(&id) {
            found.push(id);
        }
    }
    Ok(found)
}

/// The columns `selectItems` reads (`store::items`).
const ITEM_COLUMNS: &str = "items.id, items.key, items.type_id, item_types.slug, item_types.label, item_types.container, \
     items.parent_id, items.workspace_id, items.project_id, items.title, items.body, items.spec, items.pipeline_id, \
     items.step_id, items.pipeline_version_id, items.priority, items.archived_at, items.held_at, items.preview_at, \
     items.trial_at, items.created_by, items.assignee_id, items.created_at, items.updated_at";

/// `DEPENDENCY_WAITS`.
const WAITS: [&str; 3] = ["finished", "reached", "none"];

/// `toDomain` (`itemDepsRepo.ts`) of each row: a rule this build has no word for is `finished`, a
/// step only on a `reached` edge.
fn edges(connection: &Connection, statement: &str, parameters: &[Sql]) -> rusqlite::Result<Value> {
    Ok(Value::Array(
        all(connection, statement, parameters)?
            .iter()
            .map(|row| {
                let wait = match &row[2] {
                    Sql::Text(wait) if WAITS.contains(&wait.as_str()) => wait.clone(),
                    _ => "finished".to_owned(),
                };
                let wait_step_id = if wait == "reached" {
                    js(&row[3])
                } else {
                    Value::Null
                };
                json!({
                    "itemId": js(&row[0]),
                    "dependsOnId": js(&row[1]),
                    "wait": wait,
                    "waitStepId": wait_step_id,
                })
            })
            .collect(),
    ))
}
