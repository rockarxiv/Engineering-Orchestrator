//! `agentsRepo.ts`'s reads, `getAgent` and `listAgents`, and the system agent the assistant is
//! (`assistAgent`, `roles/assist.ts`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use crate::core::store::sql::{all, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};

use super::{or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getAgent" => {
            store.read(|connection| get_agent(connection, text(args, 0)).map(or_undefined))
        }
        "listAgents" => store.read(|connection| list_agents(connection).map(Value::Array)),
        // `roles/assist.ts` re-exports `architectAgent`, which W7c ports.
        "assistAgent" => crate::core::roles::architect::architect_agent(store).map(or_undefined),
        _ => return None,
    })
}

/// The `agents` columns `toDomain` reads, in drizzle's order.
const AGENT_COLUMNS: &str = "id, name, role, provider, model, instructions, prompt_hash, config, enabled, archived_at, deleted_at, project_id";

/// `toDomain` (`agentsRepo.ts`): an `agents` row as `Agent`.
pub(crate) fn agent_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let mut agent = Map::new();
    for (index, key) in [
        "id",
        "name",
        "role",
        "provider",
        "model",
        "instructions",
        "promptHash",
    ]
    .into_iter()
    .enumerate()
    {
        agent.insert(key.into(), js(&row[index]));
    }
    agent.insert("config".into(), json_column(&row[7], "agents.config")?);
    agent.insert("enabled".into(), Value::Bool(boolean(&row[8])));
    agent.insert("archivedAt".into(), js(&row[9]));
    agent.insert("deletedAt".into(), js(&row[10]));
    agent.insert("projectId".into(), js(&row[11]));
    Ok(Value::Object(agent))
}

/// `getAgent(db, id)`: the agent, archived or not, or `None` (`undefined`).
pub fn get_agent(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {AGENT_COLUMNS} FROM agents WHERE agents.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| agent_of(&row))
    .transpose()
}

/// `listAgents(db)`: every agent, archived ones included, in the table's own order (EO-186).
pub fn list_agents(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!("SELECT {AGENT_COLUMNS} FROM agents"),
        &[],
    )?
    .iter()
    .map(|row| agent_of(row))
    .collect()
}
