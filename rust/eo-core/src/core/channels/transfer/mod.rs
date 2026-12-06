//! Moving a pipeline between machines (W8 C7, `modules/pipelineTransfer.ts` behind
//! `ipc/handlers.ts`' three channels): `pipelines:export`, `pipelines:importPreflight` and
//! `pipelines:import`.
//!
//! The archive is a JSON document, not a tar: `JSON.stringify(document, null, 2)`, written to the
//! `.eo-pipeline.json` the person chose or answered as `document`. [`export`] builds it from the
//! rows, [`document`] reads one back as `parseExport` does, [`preflight`] says what it would need
//! here, and [`import`] writes it or changes nothing. The files a person picks go through the
//! core's `Machine` dialogs, as C2's attachments do.
//!
//! One implementation of the import: the gallery's "Use this" and Preview (W8 C6) write through
//! [`import::import_pipeline`] too.
//!
//! Handed back to the backend whole, where this does not judge the document: a role carrying a
//! schema that is not an installed pack's own for that role and action, or a definition whose
//! fields this cannot vouch compile (ajv decides both), and a document the schema's port cannot
//! read. A preflight that already asked the person for a file hands back the text it read, so the
//! picker is not shown twice. An export is handed back where a role's shipped schema is one the
//! core does not hold as data, rather than written without it.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/pipeline_transfer.rs`, replaying
//! `apps/shell/tests/fixtures/ported-pipeline-transfer.json` as
//! `apps/desktop/src/main/shell/ported.pipelineTransfer.test.ts` recorded it through the real
//! handlers.

pub mod document;
pub mod export;
pub mod import;
pub mod preflight;

use std::rc::Rc;
use std::sync::Arc;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use self::document::Parsed;
use self::export::Exported;
use super::checks::Checked;
use super::gallery::{Answered, Held};
use super::modules::Modules;
use crate::core::machine::Machine;
use crate::core::store::sql::{all, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::pipelines_writes::{PIPELINE_NEEDS_PROJECT, pipeline_home};
use crate::ported::{expected, object, ok, refused};

/// The channels this part answers.
pub const CHANNELS: [&str; 3] = [
    "pipelines:export",
    "pipelines:importPreflight",
    "pipelines:import",
];

/// What the three channels reach: the store, the machine's dialogs, the module catalogue (its
/// test runner and the secrets a preflight reads), and the gallery's seams, which say which
/// backends are signed in.
pub struct Transfer {
    pub store: Rc<Store>,
    pub machine: Arc<dyn Machine>,
    pub modules: Rc<Modules>,
    pub gallery: Rc<Held>,
}

// ── What the document's rows are read through ────────────────────────

/// `listItemTypes(db, projectId)`: a scope's rows, oldest first.
pub(crate) fn item_types_in(
    connection: &Connection,
    project_id: Option<&str>,
) -> rusqlite::Result<Vec<Value>> {
    let scope = project_id.map_or(Sql::Null, bound);
    let rows = all(
        connection,
        "SELECT id, project_id, pack_slug, slug, label, plural, container, spec_shape, \
         action_overrides, created_at, updated_at FROM item_types WHERE project_id IS ?1 \
         ORDER BY created_at ASC, slug ASC",
        &[scope],
    )?;
    rows.iter()
        .map(|row| {
            let shape = json_column(&row[7], "item_types.spec_shape")?;
            let overrides = json_column(&row[8], "item_types.action_overrides")?;
            Ok(json!({
                "id": js(&row[0]),
                "projectId": js(&row[1]),
                "packSlug": js(&row[2]),
                "slug": js(&row[3]),
                "label": js(&row[4]),
                "plural": js(&row[5]),
                "container": boolean(&row[6]),
                "specShape": crate::ported::projects_writes::parse_spec_shape(&shape)
                    .unwrap_or_else(crate::ported::projects_writes::empty_spec_shape),
                "actionOverrides": if overrides.is_object() { overrides } else { json!({}) },
                "createdAt": js(&row[9]),
                "updatedAt": js(&row[10]),
            }))
        })
        .collect()
}

/// `listMcpServers(db, true)`'s names, by name.
pub(crate) fn server_names(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT name FROM mcp_servers ORDER BY name ASC")?;
    statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect()
}

/// What an export and a preflight read of a catalogue server.
pub(crate) struct Server {
    pub name: String,
    pub description: String,
    /// `toConnector(row.connector)`: the setup as `ConnectorSetupSchema` reads it, or null.
    pub connector: Value,
}

/// `getMcpServerByName(db, name)`.
pub(crate) fn server_by_name(
    connection: &Connection,
    name: &str,
) -> rusqlite::Result<Option<Server>> {
    let Some(row) = first(
        connection,
        "SELECT name, description, connector FROM mcp_servers WHERE name = ?1",
        &[bound(name)],
    )?
    else {
        return Ok(None);
    };
    let stored = match &row[2] {
        Sql::Null => Value::Null,
        column => json_column(column, "mcp_servers.connector")?,
    };
    Ok(Some(Server {
        name: js(&row[0]).as_str().unwrap_or_default().to_owned(),
        description: js(&row[1]).as_str().unwrap_or_default().to_owned(),
        connector: document::connector_setup_read(&stored),
    }))
}

/// `getModuleBySlug(db, slug)`: the module of that slug, archived or not.
pub(crate) fn module_by_slug(
    connection: &Connection,
    slug: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT id FROM modules WHERE slug = ?1",
        &[bound(slug)],
    )?
    else {
        return Ok(None);
    };
    match js(&row[0]).as_str() {
        Some(id) => crate::core::repo::module_writes::module_row(connection, id),
        None => Ok(None),
    }
}

// ── Payloads ─────────────────────────────────────────────────────────

fn done<T>(value: Option<T>, issues: Vec<String>) -> Checked<T> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `z.enum(options)`'s refusal.
fn invalid_option(options: &[&str]) -> String {
    let quoted: Vec<String> = options
        .iter()
        .map(|option| format!("\"{option}\""))
        .collect();
    format!("Invalid option: expected one of {}", quoted.join("|"))
}

/// `ImportDestinationSchema.optional()`: absent, or the project it names (none for null).
fn destination(
    fields: &Map<String, Value>,
    issues: &mut Vec<String>,
) -> Option<Option<Option<String>>> {
    match fields.get("into") {
        None => Some(None),
        Some(Value::Object(into)) => match into.get("projectId") {
            Some(Value::Null) => Some(Some(None)),
            Some(Value::String(project)) => Some(Some(Some(project.clone()))),
            other => {
                issues.push(expected("string", other));
                None
            }
        },
        other => {
            issues.push(expected("object", other));
            None
        }
    }
}

/// `pipelines:export`: `{ pipelineId: z.string(), destination: z.enum(["file", "document"])
/// .default("file") }`; the pipeline, and whether the document itself is the answer.
fn export_payload(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let pipeline = match fields.get("pipelineId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let as_document = match fields.get("destination") {
        None => Some(false),
        Some(Value::String(to)) if to == "file" => Some(false),
        Some(Value::String(to)) if to == "document" => Some(true),
        Some(_) => {
            issues.push(invalid_option(&["file", "document"]));
            None
        }
    };
    done(pipeline.zip(as_document), issues)
}

/// `pipelines:importPreflight`'s payload.
struct PreflightPayload {
    document: Option<String>,
    into: Option<Option<String>>,
}

/// `z.object({ document: z.string().optional(), into: ImportDestinationSchema.optional() })
/// .default({})`.
fn preflight_payload(payload: Option<&Value>) -> Checked<PreflightPayload> {
    let empty = Map::new();
    let fields = match payload {
        None => &empty,
        given => object(given)?,
    };
    let mut issues = Vec::new();
    let document = match fields.get("document") {
        None => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let into = destination(fields, &mut issues);
    let checked = (|| {
        Some(PreflightPayload {
            document: document?,
            into: into?,
        })
    })();
    done(checked, issues)
}

/// `pipelines:import`'s payload.
struct ImportPayload {
    document: String,
    choices: Map<String, Value>,
    agents: Map<String, Value>,
    project_id: Option<String>,
    into: Option<Option<String>>,
}

fn import_payload(payload: Option<&Value>) -> Checked<ImportPayload> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let document = match fields.get("document") {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let choices = match fields.get("choices") {
        None => Some(Map::new()),
        Some(Value::Object(choices)) => {
            let mut fine = true;
            for choice in choices.values() {
                if !matches!(choice.as_str(), Some("reuse" | "import")) {
                    issues.push(invalid_option(&["reuse", "import"]));
                    fine = false;
                }
            }
            fine.then(|| choices.clone())
        }
        other => {
            issues.push(expected("record", other));
            None
        }
    };
    let agents = match fields.get("agents") {
        None => Some(Map::new()),
        Some(Value::Object(agents)) => {
            let mut fine = true;
            for agent in agents.values() {
                if !agent.is_string() {
                    issues.push(expected("string", Some(agent)));
                    fine = false;
                }
            }
            fine.then(|| agents.clone())
        }
        other => {
            issues.push(expected("record", other));
            None
        }
    };
    let project_id = match fields.get("projectId") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(project)) => Some(Some(project.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let into = destination(fields, &mut issues);
    let checked = (|| {
        Some(ImportPayload {
            document: document?,
            choices: choices?,
            agents: agents?,
            project_id: project_id?,
            into: into?,
        })
    })();
    done(checked, issues)
}

// ── The channels ─────────────────────────────────────────────────────

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

/// `pipelineHome(db, projectId)`: the project a pipeline lands on, or none where there is none,
/// it has gone, or it is the gallery's Preview.
fn home(store: &Store, project_id: Option<String>) -> Outcome<Option<String>> {
    store.read(|connection| {
        Ok(
            match pipeline_home(connection, project_id.map(Sql::Text))? {
                Some(Sql::Text(id)) => Some(id),
                _ => None,
            },
        )
    })
}

/// `importDestination(db, into)`: where the caller says, else the project the window is on.
fn import_destination(store: &Store, into: Option<Option<String>>) -> Outcome<Option<String>> {
    match into {
        Some(named) => Ok(named),
        None => store
            .read(|connection| Ok(crate::ported::items::active_project_id(connection)))?
            .map_err(Thrown),
    }
}

/// `ask(method, args, fallback)` (`platform/shell.ts`).
async fn ask(machine: &Arc<dyn Machine>, method: &str, args: Value, fallback: Value) -> Value {
    machine.ask(method, args).await.unwrap_or(fallback)
}

fn filters() -> Value {
    json!([{ "name": "EO pipeline", "extensions": ["json"] }])
}

/// `ImportPreflightViewSchema`'s reading of a preflight: its keys in the schema's order, and a
/// connector without the server it reaches through.
fn preflight_view(preflight: &Value) -> Value {
    let mut view = Map::new();
    for key in [
        "pipelineName",
        "missingBinaries",
        "missingSecrets",
        "wantsNetwork",
        "readsItems",
        "postsComments",
        "attachesFiles",
        "createsItems",
        "collisions",
        "roleSlots",
        "connectors",
        "capabilities",
        "refusal",
        "itemTypes",
        "oldNames",
        "machineSpecific",
        "moduleCount",
    ] {
        let value = match (key, &preflight[key]) {
            ("connectors", Value::Array(connectors)) => Value::Array(
                connectors
                    .iter()
                    .map(|connector| {
                        json!({
                            "slug": connector["slug"],
                            "label": connector["label"],
                            "description": connector["description"],
                            "connected": connector["connected"],
                        })
                    })
                    .collect(),
            ),
            (_, value) => value.clone(),
        };
        view.insert(key.to_owned(), value);
    }
    Value::Object(view)
}

impl Transfer {
    /// `pipelines:export`: the answer, or the payload the backend answers instead.
    async fn export(
        self,
        pipeline_id: String,
        as_document: bool,
        raw: Option<Value>,
    ) -> Outcome<Answered> {
        let answer = |written: bool, path: Value, document: Value, problem: Value| {
            Answered::Envelope(ok(json!({
                "written": written,
                "path": path,
                "document": document,
                "problem": problem,
            })))
        };
        let built = self
            .store
            .read(|connection| export::export_pipeline(connection, &pipeline_id))?;
        let built = match built {
            Exported::Document(document) => document,
            Exported::Refused(reason) => {
                return Ok(answer(false, Value::Null, Value::Null, json!(reason)));
            }
            Exported::Unjudged => return Ok(Answered::HandBack(raw)),
        };
        let serialised = crate::core::memory::js::stringify_pretty(&built);
        // A caller with no window gets the document itself and never meets a dialog.
        if as_document {
            return Ok(answer(false, Value::Null, json!(serialised), Value::Null));
        }
        // `name.replace(/[^A-Za-z0-9-_ ]/g, "")`.
        let name: String = built["pipeline"]["name"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
            .collect();
        let chosen = ask(
            &self.machine,
            "saveFile",
            json!({
                "title": "Export pipeline",
                "defaultPath": format!("{name}.eo-pipeline.json"),
                "filters": filters(),
            }),
            Value::Null,
        )
        .await;
        let Some(path) = chosen.as_str() else {
            return Ok(answer(false, Value::Null, Value::Null, Value::Null));
        };
        std::fs::write(path, serialised).map_err(thrown)?;
        Ok(answer(true, json!(path), Value::Null, Value::Null))
    }

    /// `signedInBackends(runtimes)`.
    async fn signed_in(&self) -> Outcome<Vec<String>> {
        self.gallery.seams.signed_in().await
    }

    /// `pipelines:importPreflight`: the answer, or the payload the backend answers instead.
    async fn preflight(self, payload: PreflightPayload) -> Outcome<Answered> {
        let answer = |preflight: Value, document: Value, problem: Value| {
            Answered::Envelope(ok(
                json!({ "preflight": preflight, "document": document, "problem": problem }),
            ))
        };
        // A pipeline belongs to a project: with none to land in, said before a file is asked for.
        let destination = import_destination(&self.store, payload.into.clone())?;
        let Some(project) = home(&self.store, destination)? else {
            return Ok(answer(
                Value::Null,
                Value::Null,
                json!(PIPELINE_NEEDS_PROJECT),
            ));
        };
        let signed_in = self.signed_in().await?;
        let into = || match &payload.into {
            None => Map::new(),
            Some(named) => {
                let mut into = Map::new();
                into.insert("into".into(), json!({ "projectId": named }));
                into
            }
        };
        let text = match payload.document.clone() {
            Some(text) => text,
            None => {
                let picked = ask(
                    &self.machine,
                    "pickFile",
                    json!({ "title": "Import pipeline", "filters": filters() }),
                    json!([]),
                )
                .await;
                let Some(path) = picked.get(0).and_then(Value::as_str) else {
                    return Ok(answer(Value::Null, Value::Null, Value::Null));
                };
                // `readFileSync(path, "utf8")`, which replaces what is not UTF-8.
                let bytes = std::fs::read(path).map_err(thrown)?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
        };
        // The backend's to judge, asked with the text so that no picker is shown again.
        let hand_back = |text: String| {
            let mut handed = into();
            handed.insert("document".into(), json!(text));
            Answered::HandBack(Some(Value::Object(handed)))
        };
        let parsed = match document::parse_export(&text) {
            Parsed::Document(parsed) => parsed,
            Parsed::Refused(reason) => {
                return Ok(answer(Value::Null, Value::Null, json!(reason)));
            }
            Parsed::Unjudged => return Ok(hand_back(text)),
        };
        if !import::judged_here(&parsed) {
            return Ok(hand_back(text));
        }
        let prompts =
            crate::ported::registry::development_prompts_dir(&crate::backend::development_entry());
        let secrets = self
            .modules
            .host
            .as_ref()
            .map(crate::core::jobs::module_host::ModuleHost::secret_files);
        let machine = preflight::Machine {
            secrets: secrets.as_ref(),
            prompts: &prompts,
        };
        let preflight = self.store.read(|connection| {
            Ok(preflight::preflight_import(
                connection,
                &machine,
                &parsed,
                Some(&project),
                Some(&signed_in),
            ))
        })??;
        Ok(answer(preflight_view(&preflight), json!(text), Value::Null))
    }

    /// `pipelines:import`: the answer, or the payload the backend answers instead.
    async fn import(self, payload: ImportPayload, raw: Option<Value>) -> Outcome<Answered> {
        let refused = |problem: &str| {
            Answered::Envelope(ok(json!({
                "imported": false,
                "pipelineId": null,
                "unapprovedModules": [],
                "keptDefinitions": [],
                "problem": problem,
            })))
        };
        let parsed = match document::parse_export(&payload.document) {
            Parsed::Document(parsed) => parsed,
            Parsed::Refused(reason) => return Ok(refused(&reason)),
            Parsed::Unjudged => return Ok(Answered::HandBack(raw)),
        };
        if !import::judged_here(&parsed) {
            return Ok(Answered::HandBack(raw));
        }
        // Always onto a project: the one named, otherwise the one the window is on.
        let destination = match payload.into.clone() {
            Some(named) => named,
            None => match payload.project_id.clone() {
                Some(project) => Some(project),
                None => import_destination(&self.store, None)?,
            },
        };
        let Some(project) = home(&self.store, destination)? else {
            return Ok(refused(PIPELINE_NEEDS_PROJECT));
        };
        let signed_in = self.signed_in().await?;
        let imported = import::import_pipeline(
            &self.store,
            &import::ImportInput {
                document: &parsed,
                choices: &payload.choices,
                project_id: Some(&project),
                signed_in: &signed_in,
                agents: &payload.agents,
                preview: false,
            },
        )?;
        let imported = match imported {
            Ok(imported) => imported,
            Err(reason) => return Ok(refused(&reason)),
        };
        // The cases the modules arrived with, run here: their result did not travel.
        for module in &imported.created_module_ids {
            self.modules.tests.schedule(module, false)?;
        }
        self.store.push("config:changed", json!({}));
        let kept: Vec<Value> = imported
            .kept_definitions
            .iter()
            .map(|(role, action)| json!({ "role": role, "action": action }))
            .collect();
        Ok(Answered::Envelope(ok(json!({
            "imported": true,
            "pipelineId": imported.pipeline_id,
            "unapprovedModules": imported.unapproved_modules,
            "keptDefinitions": kept,
            "problem": null,
        }))))
    }
}

/// One of [`CHANNELS`], answered when its answer comes; `None` for any other.
pub fn answer_later(
    transfer: Transfer,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Answered>> {
    let name = channel.to_owned();
    let settled = move |answered: Outcome<Answered>| match answered {
        Ok(answered) => answered,
        Err(Thrown(error)) => Answered::Envelope(super::internal_error(&name, &error)),
    };
    let refusal = |issues: Vec<String>| -> Option<LocalFuture<Answered>> {
        let refused = Answered::Envelope(refused(channel, issues));
        Some(Box::pin(std::future::ready(refused)))
    };
    match channel {
        "pipelines:export" => match export_payload(payload) {
            Err(issues) => refusal(issues),
            Ok((pipeline_id, as_document)) => {
                let raw = payload.cloned();
                Some(Box::pin(async move {
                    settled(transfer.export(pipeline_id, as_document, raw).await)
                }))
            }
        },
        "pipelines:importPreflight" => match preflight_payload(payload) {
            Err(issues) => refusal(issues),
            Ok(checked) => Some(Box::pin(async move {
                settled(transfer.preflight(checked).await)
            })),
        },
        "pipelines:import" => match import_payload(payload) {
            Err(issues) => refusal(issues),
            Ok(checked) => {
                let raw = payload.cloned();
                Some(Box::pin(async move {
                    settled(transfer.import(checked, raw).await)
                }))
            }
        },
        _ => None,
    }
}
