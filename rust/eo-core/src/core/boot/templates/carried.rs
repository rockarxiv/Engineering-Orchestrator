//! `migrateCarriedSchemas` (`actionDefinitionAdoption.ts`, EO-424): an agent whose config still
//! carries `schemasByAction` has each schema read into an action definition, and the key taken
//! out of its config.
//!
//! The core takes the key out where every carried action is one a pack ships or one already
//! defined, which writes no definition. Turning a schema into a new definition
//! (`saveActionDefinition` of `actionShapeFromSchema`) is not the core's yet: where one is
//! needed, the agents are left as they are, for a start that has a backend.

use serde_json::{Map, Value};

use crate::core::repo::agents::list_agents;
use crate::core::roles::pipeline_judgements::get_action_definition;
use crate::core::store::{Outcome, Store};

/// `CARRIED_KEY`.
const CARRIED_KEY: &str = "schemasByAction";

/// `CarriedSchemasSchema.safeParse(value).success`.
fn carried_parses(value: &Value) -> bool {
    value.as_object().is_some_and(|schemas| {
        schemas
            .values()
            .all(|schema| schema.is_boolean() || schema.is_object())
    })
}

/// What `migrateCarriedSchemas` adopted: the pairs a pack ships and those already defined.
#[derive(Default)]
pub struct Carried {
    pub packs: usize,
    pub kept: usize,
    /// The pairs that need a definition written, which the core left.
    pub left: Vec<String>,
}

/// `migrateCarriedSchemas(db, now)`.
pub fn migrate_carried_schemas(store: &Store) -> Outcome<Carried> {
    let agents = store.read(list_agents)?;
    let carrying: Vec<&Value> = agents
        .iter()
        .filter(|agent| {
            agent["archivedAt"].is_null()
                && agent["config"]
                    .as_object()
                    .is_some_and(|config| config.contains_key(CARRIED_KEY))
        })
        .collect();
    let mut carried = Carried::default();
    for agent in &carrying {
        let role = agent["role"].as_str().unwrap_or_default();
        let schemas = &agent["config"][CARRIED_KEY];
        if !carried_parses(schemas) {
            continue;
        }
        for action in schemas.as_object().into_iter().flat_map(Map::keys) {
            if crate::ported::registry::role_ships_action(role, action) {
                carried.packs += 1;
            } else if get_action_definition(store, role.trim(), action)?.is_some() {
                carried.kept += 1;
            } else {
                carried.left.push(format!("{role}/{action}"));
            }
        }
    }
    if !carried.left.is_empty() {
        return Ok(carried);
    }
    let now = store.now();
    for agent in carrying {
        let mut config = agent["config"].as_object().cloned().unwrap_or_default();
        config.shift_remove(CARRIED_KEY);
        let id = agent["id"].as_str().unwrap_or_default().to_owned();
        store.write(|connection| {
            connection.execute(
                "UPDATE agents SET config = ?2, updated_at = ?3, revision = agents.revision + 1 WHERE agents.id = ?1",
                rusqlite::params![id, crate::core::store::sql::json_text(&Value::Object(config)), now],
            )
        })?;
    }
    Ok(carried)
}
