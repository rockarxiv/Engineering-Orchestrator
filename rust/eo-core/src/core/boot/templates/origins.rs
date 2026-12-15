//! Where a pipeline came from (`db/repos/pipelineOriginsRepo.ts`, EO-531), and the one-time
//! backfill that records it for the pipelines that predate origins (`gallery/origins.ts`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::export::pipeline_export;
use super::graph::parsed;
use super::history::{TemplateHistory, TemplateVersion, compare_template_versions};
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::{list_routes_for_pipeline, list_steps_for_pipeline};
use crate::core::store::sql::{all, bind, bound, first, js, json_text};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::agents_writes::js_stringify;
use crate::ported::write::Writer;

type R<T> = rusqlite::Result<T>;

/// `ORIGINS_BACKFILLED_KEY`.
pub const ORIGINS_BACKFILLED_KEY: &str = "templates.originsBackfilledAt";

/// `PipelineOrigin`.
#[derive(Debug, Clone)]
pub struct PipelineOrigin {
    pub pipeline_id: String,
    pub slug: String,
    pub version: String,
    pub base_id: String,
    pub base: Value,
    /// Template step id to this installation's, in the column's order.
    pub step_ids: Map<String, Value>,
}

impl PipelineOrigin {
    /// `Object.keys(origin.stepIds)`.
    pub fn held(&self) -> Value {
        Value::Array(
            self.step_ids
                .keys()
                .map(|key| Value::from(key.as_str()))
                .collect(),
        )
    }

    /// `origin.stepIds[id]`.
    pub fn local(&self, id: &str) -> Option<&str> {
        self.step_ids.get(id).and_then(Value::as_str)
    }
}

/// `stepIdsOf(value)`: the string-to-string entries.
pub fn step_ids_of(value: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Value::Object(fields) = value {
        for (key, id) in fields {
            if id.is_string() {
                out.insert(key.clone(), id.clone());
            }
        }
    }
    out
}

/// The SHA-256 of a document's `JSON.stringify`, as `storeTemplateSnapshot` keys a stored copy.
pub fn template_digest(document: &Value) -> String {
    digest_of(&js_stringify(document))
}

fn digest_of(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `storeTemplateSnapshot(db, document)`: the stored copy's id, reused where one of this slug,
/// version and digest is there.
pub fn store_template_snapshot(
    connection: &Connection,
    writer: &Writer,
    document: &Value,
) -> R<String> {
    let template = &document["template"];
    let slug = template["slug"].as_str().unwrap_or_default();
    let version = template["version"].as_str().unwrap_or_default();
    let text = js_stringify(document);
    let digest = digest_of(&text);
    if let Some(row) = first(
        connection,
        "SELECT id FROM template_versions WHERE (template_versions.slug = ?1 AND template_versions.version = ?2 AND template_versions.digest = ?3)",
        &[bound(slug), bound(version), bound(&digest)],
    )? && let Sql::Text(id) = &row[0]
    {
        return Ok(id.clone());
    }
    let id = writer.new_id();
    connection.execute(
        "INSERT INTO template_versions (id, slug, version, digest, document, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![id, slug, version, digest, text, writer.now()],
    )?;
    Ok(id)
}

/// `recordPipelineOrigin(db, input)`. `base_moved_at` is `None` for `undefined` (now).
pub fn record_pipeline_origin(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
    document: &Value,
    step_ids: &Map<String, Value>,
    base_moved_at: Option<Value>,
) -> R<()> {
    let base_id = store_template_snapshot(connection, writer, document)?;
    let moved = base_moved_at.unwrap_or_else(|| json!(writer.now()));
    connection.execute(
        "UPDATE pipelines SET template_slug = ?2, template_version = ?3, template_base_id = ?4, template_step_ids = ?5, \
         template_base_moved_at = ?6 WHERE pipelines.id = ?1",
        rusqlite::params![
            pipeline_id,
            bind(&document["template"]["slug"]),
            bind(&document["template"]["version"]),
            base_id,
            json_text(&Value::Object(step_ids.clone())),
            bind(&moved),
        ],
    )?;
    Ok(())
}

/// `getPipelineOrigin(db, pipelineId)`.
pub fn get_pipeline_origin(
    connection: &Connection,
    pipeline_id: &str,
) -> R<Option<PipelineOrigin>> {
    let Some(row) = first(
        connection,
        "SELECT template_slug, template_version, template_base_id, template_step_ids FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    let (Sql::Text(slug), Sql::Text(version), Sql::Text(base_id)) = (&row[0], &row[1], &row[2])
    else {
        return Ok(None);
    };
    let step_ids = parsed(&row[3], "pipelines.template_step_ids")?;
    let Some(base) = template_snapshot(connection, base_id)? else {
        return Ok(None);
    };
    Ok(Some(PipelineOrigin {
        pipeline_id: pipeline_id.to_owned(),
        slug: slug.clone(),
        version: version.clone(),
        base_id: base_id.clone(),
        base,
        step_ids: step_ids_of(&step_ids),
    }))
}

/// `getTemplateSnapshot(db, id)`: the stored document, parsed, or `None`.
pub fn template_snapshot(connection: &Connection, id: &str) -> R<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT document FROM template_versions WHERE template_versions.id = ?1",
        &[bound(id)],
    )?
    else {
        return Ok(None);
    };
    Ok(pipeline_export(&parsed(
        &row[0],
        "template_versions.document",
    )?))
}

/// `TemplateBoardHolder`.
#[derive(Debug, Clone)]
pub struct Holder {
    pub pipeline_id: String,
    pub step_ids: Map<String, Value>,
}

/// `templateBoardHolders(db, slug, projectId)`.
pub fn template_board_holders(
    connection: &Connection,
    slug: &str,
    project_id: &Value,
) -> R<Vec<Holder>> {
    let rows = match project_id.as_str() {
        None => all(
            connection,
            "SELECT id, template_step_ids FROM pipelines WHERE (pipelines.template_slug = ?1 AND pipelines.trial_at IS NULL AND pipelines.project_id IS NULL)",
            &[bound(slug)],
        )?,
        Some(project) => all(
            connection,
            "SELECT id, template_step_ids FROM pipelines WHERE (pipelines.template_slug = ?1 AND pipelines.trial_at IS NULL AND pipelines.project_id = ?2)",
            &[bound(slug), bound(project)],
        )?,
    };
    rows.iter()
        .map(|row| {
            Ok(Holder {
                pipeline_id: crate::core::store::sql::text(&row[0]).unwrap_or_default(),
                step_ids: step_ids_of(&parsed(&row[1], "pipelines.template_step_ids")?),
            })
        })
        .collect()
}

/// `pipelinesWithoutOrigin(db)`.
fn pipelines_without_origin(connection: &Connection) -> R<Vec<String>> {
    Ok(all(
        connection,
        "SELECT id FROM pipelines WHERE (pipelines.template_slug IS NULL AND pipelines.trial_at IS NULL)",
        &[],
    )?
    .iter()
    .filter_map(|row| crate::core::store::sql::text(&row[0]))
    .collect())
}

/// `recordAppliedTemplateUpdate(db, pipelineId, applied)`.
pub fn record_applied_template_update(
    connection: &Connection,
    pipeline_id: &str,
    version: &str,
    pipeline_version: &Value,
    at: i64,
) -> R<()> {
    connection.execute(
        "UPDATE pipelines SET template_applied = ?2 WHERE pipelines.id = ?1",
        rusqlite::params![
            pipeline_id,
            json_text(
                &json!({ "version": version, "pipelineVersion": pipeline_version, "at": at })
            )
        ],
    )?;
    Ok(())
}

// ── The backfill ────────────────────────────────────────────────────

/// `MATCHED_SETTINGS`.
const MATCHED_SETTINGS: [&str; 5] = ["type", "entryAction", "ownerRole", "watch", "results"];

struct Candidate<'h> {
    version: &'h TemplateVersion,
    matched: usize,
    missing: usize,
    differing: usize,
}

/// `matchTemplateVersion(stepIds, history, steps, routes)`: the version the held steps match
/// best, and the template ids they hold.
pub fn match_template_version<'h>(
    held: &[String],
    history: &'h TemplateHistory,
    steps: &[Value],
    routes: Option<&[Value]>,
) -> Option<(&'h TemplateVersion, Map<String, Value>)> {
    let mut best: Option<Candidate<'h>> = None;
    for (_, versions) in &history.0 {
        for version in versions {
            let ids: Vec<&str> = version.document["steps"]
                .as_array()
                .map(|steps| {
                    steps
                        .iter()
                        .filter_map(|step| step["id"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            let matched = ids
                .iter()
                .filter(|id| held.iter().any(|held| held == *id))
                .count();
            let missing = ids.len() - matched;
            if ids.is_empty() || matched * 2 <= ids.len() {
                continue;
            }
            let candidate = Candidate {
                version,
                matched,
                missing,
                differing: differing_settings(version, steps)
                    + differing_routes(version, held, routes),
            };
            if best.as_ref().is_none_or(|best| better(&candidate, best)) {
                best = Some(candidate);
            }
        }
    }
    let best = best?;
    let mut map = Map::new();
    for step in best.version.document["steps"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(id) = step["id"].as_str()
            && held.iter().any(|held| held == id)
        {
            map.insert(id.to_owned(), Value::from(id));
        }
    }
    Some((best.version, map))
}

fn differing_settings(version: &TemplateVersion, steps: &[Value]) -> usize {
    let mut differing = 0;
    for step in version.document["steps"].as_array().into_iter().flatten() {
        let Some(held) = steps.iter().rev().find(|held| held["id"] == step["id"]) else {
            continue;
        };
        for field in MATCHED_SETTINGS {
            let theirs = step
                .get(field)
                .cloned()
                .unwrap_or_else(eo_js::undefined_value);
            let ours = held
                .get(field)
                .cloned()
                .unwrap_or_else(eo_js::undefined_value);
            if !templatemerge_rs::port::same_value(theirs, ours).unwrap_or(false) {
                differing += 1;
            }
        }
    }
    differing
}

fn differing_routes(version: &TemplateVersion, held: &[String], routes: Option<&[Value]>) -> usize {
    let Some(routes) = routes else {
        return 0;
    };
    let limit_of = |route: &Value| match route.get("traversalLimit") {
        None | Some(Value::Null) => Value::Null,
        Some(limit) => limit.clone(),
    };
    let mut differing = 0;
    for route in version.document["routes"].as_array().into_iter().flatten() {
        let from = route["fromStepId"].as_str().unwrap_or_default();
        if !held.iter().any(|held| held == from) {
            continue;
        }
        let found = routes.iter().rev().find(|held| {
            held["fromStepId"] == route["fromStepId"] && held["resultKey"] == route["resultKey"]
        });
        match found {
            None => differing += 1,
            Some(found) => {
                let (theirs, ours) = (limit_of(route), limit_of(found));
                if !same_number(&theirs, &ours) {
                    differing += 1;
                }
            }
        }
    }
    differing
}

fn same_number(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a.is_null() && b.is_null(),
    }
}

fn better(candidate: &Candidate<'_>, current: &Candidate<'_>) -> bool {
    if candidate.matched != current.matched {
        return candidate.matched > current.matched;
    }
    if candidate.missing != current.missing {
        return candidate.missing < current.missing;
    }
    if candidate.differing != current.differing {
        return candidate.differing < current.differing;
    }
    compare_template_versions(&candidate.version.version, &current.version.version).is_gt()
}

/// One pipeline the backfill recorded.
pub struct Recorded {
    pub pipeline_id: String,
    pub slug: String,
    pub version: String,
}

/// `backfillPipelineOrigins(db, history)`: whether it ran, and what it recorded.
pub fn backfill_pipeline_origins(
    store: &Store,
    history: &TemplateHistory,
) -> Outcome<Option<Vec<Recorded>>> {
    let set = store.read(|connection| {
        crate::core::repo::settings::get_setting(connection, ORIGINS_BACKFILLED_KEY, &Value::Null)
    })?;
    if !set.is_null() || history.is_empty() {
        return Ok(None);
    }
    let writer = store.writer().clone();
    let recorded = store.write(|connection| {
        let agents = Value::Array(list_agents(connection)?);
        let mut recorded = Vec::new();
        for pipeline_id in pipelines_without_origin(connection)? {
            let steps: Vec<Value> = list_steps_for_pipeline(connection, &pipeline_id)?
                .into_iter()
                .map(|step| desktop_stepagents_rs::port::with_kind(agents.clone(), step))
                .collect::<Result<_, _>>()
                .map_err(super::graph::broken)?;
            let routes = list_routes_for_pipeline(connection, &pipeline_id)?;
            let held: Vec<String> = steps
                .iter()
                .map(|step| step["id"].as_str().unwrap_or_default().to_owned())
                .collect();
            let Some((version, step_ids)) =
                match_template_version(&held, history, &steps, Some(&routes))
            else {
                continue;
            };
            record_pipeline_origin(
                connection,
                &writer,
                &pipeline_id,
                &version.document,
                &step_ids,
                Some(Value::Null),
            )?;
            recorded.push(Recorded {
                pipeline_id,
                slug: version.slug.clone(),
                version: version.version.clone(),
            });
        }
        connection.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = ?2, updated_at = ?3",
            rusqlite::params![
                ORIGINS_BACKFILLED_KEY,
                writer.now().to_string(),
                writer.now()
            ],
        )?;
        Ok(recorded)
    })?;
    Ok(Some(recorded))
}

/// What a step column reads as JavaScript sees it, for the few the passes read raw.
pub fn js_column(value: &Sql) -> Value {
    js(value)
}

/// A thrown message, as the passes carry one.
pub fn thrown(message: impl Into<String>) -> Thrown {
    Thrown(message.into())
}
