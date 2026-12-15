//! `itemWatchesRepo.ts`'s reads — a step's keep-checking state for an item, all of them, those on
//! the steps items stand on, and which stay on a step a watch belongs to — and
//! `policy/personBudget.ts`'s `ownerOfItem`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::items::get_item;
use crate::core::store::sql::{all, bind, bound, first, js, json_column, marks};
use crate::core::store::{Outcome, Store};

use super::{arg, or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getItemWatch" => store.read(|c| {
            watches(
                c,
                "FROM item_watches WHERE (item_watches.item_id = ?1 AND item_watches.step_id = ?2)",
                &[bound(text(args, 0)), bound(text(args, 1))],
            )
            .map(|found| or_undefined(found.into_iter().next()))
        }),
        "listItemWatches" => {
            store.read(|c| watches(c, "FROM item_watches", &[]).map(Value::Array))
        }
        "listItemWatchesOnCurrentSteps" => store.read(|c| {
            let ids = arg(args, 0).as_array().cloned().unwrap_or_default();
            if ids.is_empty() {
                return Ok(json!([]));
            }
            let parameters: Vec<Sql> = ids.iter().map(bind).collect();
            watches(
                c,
                &format!(
                    "FROM item_watches INNER JOIN items ON (items.id = item_watches.item_id AND items.step_id = item_watches.step_id) \
                     WHERE item_watches.item_id IN {}",
                    marks(1, parameters.len())
                ),
                &parameters,
            )
            .map(Value::Array)
        }),
        "watchStayOf" => store.read(|c| watch_stay_of(c, arg(args, 0)).map(Value::String)),
        "ownerOfItem" => store.read(|c| owner_of_item(c, text(args, 0))),
        _ => return None,
    })
}

const WATCH_COLUMNS: &str = "item_watches.id, item_watches.item_id, item_watches.step_id, item_watches.initiation_id, \
     item_watches.started_at, item_watches.last_checked_at, item_watches.next_check_at, item_watches.checks, \
     item_watches.consecutive_failures, item_watches.last_error, item_watches.posted_news_ids, item_watches.updated_at";

/// `toDomain` (`itemWatchesRepo.ts`) of each row `from` answers.
pub(crate) fn watches(
    connection: &Connection,
    from: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!("SELECT {WATCH_COLUMNS} {from}"),
        parameters,
    )?
    .iter()
    .map(|row| {
        // Anything not a list of strings reads as nothing posted.
        let posted = match json_column(&row[10], "item_watches.posted_news_ids")? {
            Value::Array(ids) => ids.into_iter().filter(Value::is_string).collect(),
            _ => Vec::new(),
        };
        Ok(json!({
            "id": js(&row[0]),
            "itemId": js(&row[1]),
            "stepId": js(&row[2]),
            "initiationId": js(&row[3]),
            "startedAt": js(&row[4]),
            "lastCheckedAt": js(&row[5]),
            "nextCheckAt": js(&row[6]),
            "checks": js(&row[7]),
            "consecutiveFailures": js(&row[8]),
            "lastError": js(&row[9]),
            "postedNewsIds": posted,
            "updatedAt": js(&row[11]),
        }))
    })
    .collect()
}

/// A value as a template literal writes it.
fn template(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) => "null".to_owned(),
        Some(other) if crate::core::unported::is_undefined(other) => "undefined".to_owned(),
        Some(other) => other.to_string(),
    }
}

/// `watchStayOf(db, item)`: the move that brought the item onto its step, or the stay of an item
/// that was made there.
pub fn watch_stay_of(connection: &Connection, item: &Value) -> rusqlite::Result<String> {
    let step_id = item.get("stepId").cloned().unwrap_or(Value::Null);
    let entry = all(
        connection,
        "SELECT id, to_step_id FROM transitions WHERE transitions.item_id = ?1 ORDER BY transitions.ts ASC, transitions.id ASC",
        &[item.get("id").map_or(Sql::Null, bind)],
    )?
    .into_iter()
    .rfind(|row| js(&row[1]) == step_id);
    Ok(match entry {
        Some(row) => template(Some(&js(&row[0]))),
        None => format!(
            "initial:{}:{}",
            template(item.get("id")),
            template(item.get("stepId"))
        ),
    })
}

/// `ownerOfItem(db, itemId)`: who owns the item's project, or `null`.
pub fn owner_of_item(connection: &Connection, item_id: &str) -> rusqlite::Result<Value> {
    let Some(item) = get_item(connection, item_id)? else {
        return Ok(Value::Null);
    };
    let Some(project_id) = item["projectId"].as_str() else {
        return Ok(Value::Null);
    };
    Ok(first(
        connection,
        "SELECT owner_id FROM projects WHERE projects.id = ?1",
        &[bound(project_id)],
    )?
    .map_or(Value::Null, |row| js(&row[0])))
}
