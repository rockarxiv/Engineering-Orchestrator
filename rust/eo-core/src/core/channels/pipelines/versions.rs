//! `pipelineVersionsCommand` (`ipc/pipelineCommands.ts`): `pipeline:versions` on the core's store
//! (W8 C4a) — a pipeline's history with each version's author, the one it is on, one version's
//! graph as the editor drafts it (*Restore*, EO-359), the difference between two versions, and
//! what a diverged copy changed against the version it was based on (EO-331). Writes nothing.
//!
//! The comparison is `diffVersions`, the gated port of `packages/core/src/pipelineVersions.ts`
//! (`core-pipelineversions-rs`), over the documents as `diffableGraph` reads them.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::jobs::versions::{Snapshot, live_snapshot, stored_snapshot};
use crate::core::store::sql::{all, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, refuse};

/// One `pipeline_versions` row as `toVersion` reads it, with its id kept apart for the reads.
struct Version {
    id: Sql,
    number: Value,
    view: Value,
}

/// The fields of `value` named, in that order, where it has them.
fn picked(value: &Map<String, Value>, keys: &[&str]) -> Value {
    let mut out = Map::new();
    for key in keys {
        if let Some(field) = value.get(*key) {
            out.insert((*key).to_owned(), field.clone());
        }
    }
    Value::Object(out)
}

/// `listPipelineVersions(db, pipelineId)`, each with `createdByName` (`versionAuthorName`).
fn versions_of(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Vec<Version>> {
    let rows = all(
        connection,
        "SELECT id, pipeline_id, number, created_at, created_by, release_notes FROM pipeline_versions \
         WHERE pipeline_versions.pipeline_id = ?1 ORDER BY pipeline_versions.number ASC",
        &[bound(pipeline_id)],
    )?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        let created_by = js(&row[4]);
        let created_by_name = match &created_by {
            Value::String(author) => {
                crate::ported::pipelines::step_views::version_author_name(connection, author)
                    .map_err(refuse)?
            }
            _ => Value::Null,
        };
        versions.push(Version {
            id: row[0].clone(),
            number: js(&row[2]),
            view: json!({
                "id": js(&row[0]),
                "pipelineId": js(&row[1]),
                "number": js(&row[2]),
                "createdAt": js(&row[3]),
                "createdBy": created_by,
                "createdByName": created_by_name,
                "releaseNotes": js(&row[5]),
            }),
        });
    }
    Ok(versions)
}

/// `diffableGraph(snapshot)`: the document as a comparison reads it.
pub(super) fn diffable(number: &Value, snapshot: &Snapshot) -> Value {
    let steps: Vec<Value> = snapshot
        .steps
        .iter()
        .map(|step| {
            let mut read = picked(
                step,
                &[
                    "id",
                    "position",
                    "name",
                    "type",
                    "agentId",
                    "entryAction",
                    "instructionsSummary",
                    "isTerminal",
                    "planMode",
                    "offBoard",
                    "watch",
                    "moduleVersion",
                    "brief",
                ],
            );
            let results: Vec<Value> = step
                .get("results")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|result| {
                    result.as_object().map_or(Value::Null, |result| {
                        picked(result, &["key", "label", "tone", "requiresComment"])
                    })
                })
                .collect();
            if let Value::Object(fields) = &mut read {
                fields.insert("results".into(), Value::Array(results));
            }
            read
        })
        .collect();
    let routes: Vec<Value> = snapshot
        .routes
        .iter()
        .map(|route| {
            picked(
                route,
                &[
                    "fromStepId",
                    "resultKey",
                    "label",
                    "target",
                    "tone",
                    "position",
                    "traversalLimit",
                ],
            )
        })
        .collect();
    json!({
        "number": number,
        "entryRules": snapshot.entry_rules,
        "steps": steps,
        "routes": routes,
    })
}

/// `agentNamesById(db)` and `moduleNamesById(db)`, as the port reads a `Map`.
pub(super) fn names_by_id(connection: &Connection, table: &str) -> rusqlite::Result<Value> {
    let pairs: Vec<Value> = all(connection, &format!("SELECT id, name FROM {table}"), &[])?
        .iter()
        .map(|row| json!([js(&row[0]), js(&row[1])]))
        .collect();
    Ok(json!({ "$map": pairs }))
}

fn diff(connection: &Connection, from: Value, to: Value) -> rusqlite::Result<Value> {
    core_pipelineversions_rs::port::diff_versions(
        from,
        to,
        Some(names_by_id(connection, "modules")?),
        Some(names_by_id(connection, "agents")?),
    )
    .map_err(refuse)
}

/// `localChanges(db, pipelineId)` (EO-331): the live graph against the version a diverged copy
/// was based on; null where nothing here diverged or that version's document is not here.
fn local_changes(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Value> {
    let Some(based_on) = super::suggestions::diverged_from(connection, pipeline_id)? else {
        return Ok(Value::Null);
    };
    let Some(base) = first(
        connection,
        "SELECT number FROM pipeline_versions WHERE pipeline_versions.id = ?1",
        &[bound(&based_on)],
    )?
    else {
        return Ok(Value::Null);
    };
    let number = js(&base[0]);
    let Some(before) = stored_snapshot(connection, &bound(&based_on))? else {
        return Ok(Value::Null);
    };
    let live = live_snapshot(connection, pipeline_id)?;
    let diff = diff(
        connection,
        diffable(&number, &before),
        diffable(&number, &live),
    )?;
    Ok(json!({ "basedOn": number, "diff": diff }))
}

/// `draftOfVersion(db, rows, number)` (EO-359): the version's graph as the editor drafts it, its
/// off-board steps left out; null where the pipeline has no such version or its document is not
/// one this build reads.
fn draft_of_version(
    connection: &Connection,
    versions: &[Version],
    number: &Value,
) -> rusqlite::Result<Value> {
    let Some(version) = versions.iter().find(|version| version.number == *number) else {
        return Ok(Value::Null);
    };
    let Some(snapshot) = stored_snapshot(connection, &version.id)? else {
        return Ok(Value::Null);
    };
    let steps: Vec<Value> = snapshot
        .steps
        .iter()
        .filter(|step| step.get("offBoard") != Some(&Value::Bool(true)))
        .map(|step| {
            picked(
                step,
                &[
                    "id",
                    "pipelineId",
                    "position",
                    "name",
                    "type",
                    "agentId",
                    "entryAction",
                    "instructionsSummary",
                    "isTerminal",
                    "planMode",
                    "workspaceMode",
                    "workspaceId",
                    "inputs",
                    "timeoutMs",
                    "watch",
                    "results",
                    "moduleVersion",
                    "brief",
                ],
            )
        })
        .collect();
    let routes: Vec<Value> = snapshot
        .routes
        .iter()
        .map(|route| {
            picked(
                route,
                &[
                    "id",
                    "pipelineId",
                    "fromStepId",
                    "resultKey",
                    "label",
                    "tone",
                    "target",
                    "position",
                    "traversalLimit",
                ],
            )
        })
        .collect();
    Ok(json!({
        "number": number,
        "steps": steps,
        "routes": routes,
        "entryStepId": snapshot.entry_step_id,
        "entryRules": snapshot.entry_rules,
    }))
}

/// `pipelineVersionsCommand(db, input)`, `input` as the contract parsed it.
pub fn versions(store: &Store, input: &Value) -> Outcome<Value> {
    let pipeline_id = input["pipelineId"].as_str().unwrap_or_default();
    let answer = store.read(|connection| {
        let rows = versions_of(connection, pipeline_id)?;
        let views: Vec<Value> = rows.iter().map(|version| version.view.clone()).collect();
        let local = local_changes(connection, pipeline_id)?;
        let current = match first(
            connection,
            "SELECT pipeline_versions.number FROM pipelines \
             JOIN pipeline_versions ON pipeline_versions.id = pipelines.current_version_id \
             WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )? {
            Some(row) => js(&row[0]),
            None => Value::Null,
        };
        let graph = match input.get("graph") {
            Some(number) if !number.is_null() => draft_of_version(connection, &rows, number)?,
            _ => Value::Null,
        };
        let asked = |key: &str| input.get(key).filter(|number| !number.is_null());
        let to = asked("to")
            .and_then(|number| rows.iter().find(|version| version.number == *number))
            .or_else(|| rows.last());
        let from = asked("from")
            .and_then(|number| rows.iter().find(|version| version.number == *number))
            .or_else(|| {
                let to = to?.number.as_f64()?;
                rows.iter()
                    .rfind(|version| version.number.as_f64().is_some_and(|number| number < to))
            });
        let compared = match (from, to) {
            (Some(from), Some(to)) => {
                match (
                    stored_snapshot(connection, &from.id)?,
                    stored_snapshot(connection, &to.id)?,
                ) {
                    (Some(before), Some(after)) => diff(
                        connection,
                        diffable(&from.number, &before),
                        diffable(&to.number, &after),
                    )?,
                    _ => Value::Null,
                }
            }
            _ => Value::Null,
        };
        Ok(json!({
            "versions": views,
            "current": current,
            "graph": graph,
            "diff": compared,
            "local": local,
        }))
    })?;
    if answer["current"].is_null()
        || answer["current"]
            .as_f64()
            .is_some_and(|number| number > 0.0 && number.fract() == 0.0)
    {
        Ok(answer)
    } else {
        Err(Thrown("the answer fails its own schema".into()))
    }
}
