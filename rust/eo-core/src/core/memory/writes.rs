//! A write to memory, made in this database (EO-478, EO-482): `memory/memoryWrites.ts`'s
//! `applyMemoryWrite`, the one place a `MemoryWriteRequest` turns into the memories repo's write,
//! whichever record owns the project. An edit retires and inserts, a note retires what it
//! replaces and inserts (EO-594), a retirement and a restore stamp and clear; nothing is deleted.

use serde_json::{Map, Value, json};

use crate::core::store::Outcome;
use crate::core::unported::Deps;

use super::js::{get, is_null, text};

/// `applyMemoryWrite(db, request, person, projectId?)`.
pub fn apply_memory_write(
    deps: Deps<'_>,
    request: &Value,
    person: &Value,
    project_id: Option<&Value>,
) -> Outcome<Value> {
    let field = |key: &str| get(request, key).cloned().unwrap_or(Value::Null);
    match text(request, "op") {
        Some("note") => {
            let item = get(request, "item").unwrap_or(&Value::Null);
            let mut source = Map::new();
            source.insert("type".into(), json!("run"));
            source.insert("runId".into(), field("runId"));
            source.insert(
                "itemId".into(),
                get(item, "id").cloned().unwrap_or(Value::Null),
            );
            if get(request, "extracted") == Some(&Value::Bool(true)) {
                source.insert("extracted".into(), Value::Bool(true));
            }
            let mut note = Map::new();
            note.insert("scope".into(), field("scope"));
            note.insert("body".into(), field("body"));
            note.insert("source".into(), Value::Object(source));
            if !is_null(item, "projectId")
                && let Some(project) = get(item, "projectId")
            {
                note.insert("projectId".into(), project.clone());
            }
            if let Some(now) = get(request, "now") {
                note.insert("now".into(), now.clone());
            }
            note.insert(
                "replaces".into(),
                get(request, "replaces")
                    .filter(|given| !given.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!([])),
            );
            note.insert(
                "scopes".into(),
                get(request, "scopes")
                    .filter(|given| !given.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!([])),
            );
            if let Some(id) = get(request, "id") {
                note.insert("id".into(), id.clone());
            }
            deps.ask("noteMemory", vec![Value::Object(note)])
        }
        Some("add") => {
            let mut add = Map::new();
            add.insert("scope".into(), field("scope"));
            add.insert("body".into(), field("body"));
            add.insert("source".into(), person.clone());
            if let Some(project) = project_id {
                add.insert("projectId".into(), project.clone());
            }
            deps.ask("addMemory", vec![Value::Object(add)])
        }
        Some("edit") => deps.ask(
            "editMemory",
            vec![field("id"), field("body"), person.clone()],
        ),
        Some("retire") => deps.ask(
            "retireMemory",
            vec![field("id"), json!({ "reason": "retired" })],
        ),
        Some("restore") => deps.ask("restoreMemory", vec![field("id")]),
        _ => Ok(eo_js::undefined_value()),
    }
}
