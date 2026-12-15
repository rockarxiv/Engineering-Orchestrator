//! Publishing a section, rolling one back, and saying what either would cost (EO-329,
//! ARCHITECTURE.md, "Publish, lock and versions"): `ipc/sectionCommands.ts`.
//!
//! - [`list`] — `listSectionsCommand`: what this installation has published, newest first, what
//!   that locks here (`lockedSections`: nothing on the record itself), and `SECTION_LOCK_TEXT`.
//! - [`preflight`] — `publishPreflightCommand`: the confirmation, with nothing written.
//! - [`publish`] — `publishSectionCommand`: refused on a replica and for policy; the pipelines
//!   section published per live pipeline at the version it is on (`ensureCurrentVersion`), or
//!   rolled back to an older one first (`restoreVersion`, the same strand refusal a save meets),
//!   with the modules its `module` steps run as the row's document (`sectionDocument`); the
//!   connectors section with no document; the agents section with the installation's agents and
//!   their tool surfaces (its projects' own agents offered again on the sync), and the packs
//!   section with its skills and their reported versions (W8 LD-3). An agent whose stored config
//!   `PublishedAgentSchema` would refuse (not an object) is the backend's to throw over
//!   ([`Published::HandBack`]).
//!
//! The graph a rollback writes is the version's own frozen document (invariant 7); nothing here
//! moves an item (invariant 1: work in flight finishes on the version it entered on).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::channels::checks::Acting;
use crate::core::channels::identity::people::acting_caller;
use crate::core::record::configuration::{document_of, publish_section};
use crate::core::repo::pipelines::list_pipelines;
use crate::core::repo::versions::pipeline_version_by_number;
use crate::core::store::sql::{all, bound, first, js, json_column, text};
use crate::core::store::{Outcome, Store, Thrown, refuse};

/// `PUBLISHED_SECTIONS`.
pub const PUBLISHED_SECTIONS: [&str; 5] = ["pipelines", "agents", "packs", "connectors", "policy"];

/// `SECTION_LOCK_TEXT` (`packages/core/src/sections.ts`).
// recorded-literal: the constant SECTION_LOCK_TEXT from @eo/core
const SECTION_LOCK_TEXT: &str = "Steps, routes and prompts are managed by your organisation. Your sign-ins, local folders and personal secrets are yours.";

/// `POLICY_IS_PUBLISHED_ELSEWHERE`.
const POLICY_IS_PUBLISHED_ELSEWHERE: &str = "Policy is published from Settings \u{2192} Policy, which is where the allowed backends, the per-person budget, the MCP servers your organisation publishes and its secrets are set together.";

/// `NOT_THE_RECORD`.
const NOT_THE_RECORD: &str = "This machine is a desktop, not your organisation's record. Publishing and rolling back are done on the server, by an administrator.";

/// `sections:publishPreflight`'s payload as zod leaves it.
pub struct Preflight {
    pub section: String,
    pub pipeline_id: Option<String>,
    pub version_number: Option<Value>,
}

/// `sections:publish`'s payload as zod leaves it.
pub struct Publish {
    pub section: String,
    pub pipeline_id: Option<String>,
    pub version_number: Option<Value>,
    pub acting: Acting,
}

/// What [`publish`] answers: the channel's answer, or the request handed back to the backend.
pub enum Published {
    Answer(Value),
    HandBack,
}

/// `toView(row)`, from `SELECT section, subject_id, version_id, version_number, published_at,
/// published_by, published_by_name, document`.
fn view_of(row: &[Sql]) -> rusqlite::Result<Value> {
    Ok(json!({
        "section": js(&row[0]),
        "subjectId": js(&row[1]),
        "versionId": js(&row[2]),
        "versionNumber": js(&row[3]),
        "publishedAt": js(&row[4]),
        "publishedBy": js(&row[5]),
        "publishedByName": js(&row[6]),
        "document": document_of(&json_column(&row[7], "published_sections.document")?),
    }))
}

const VIEW_COLUMNS: &str = "section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document";

/// `listSectionsCommand(db)`.
pub fn list(store: &Store) -> Outcome<Value> {
    // `lockedSections`: asked before the read, which holds the connection `isReplica` reads.
    let replica = store.is_replica(None);
    store.read(|connection| {
        let published = all(
            connection,
            &format!(
                "SELECT {VIEW_COLUMNS} FROM published_sections ORDER BY published_sections.published_at DESC, published_sections.section"
            ),
            &[],
        )?
        .iter()
        .map(|row| view_of(row))
        .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut locked = Vec::new();
        if replica {
            for section in PUBLISHED_SECTIONS {
                if first(
                    connection,
                    "SELECT section FROM published_sections WHERE published_sections.section = ?1 LIMIT 1",
                    &[bound(section)],
                )?
                .is_some()
                {
                    locked.push(json!(section));
                }
            }
        }
        Ok(json!({ "published": published, "locked": locked, "lockText": SECTION_LOCK_TEXT }))
    })
}

/// `PublishTarget`.
struct Target {
    pipeline_ids: Vec<String>,
    /// The version each named pipeline goes back to: `(pipelineId, id, number)`.
    versions: Vec<(String, Sql, Sql)>,
}

/// `resolveTarget(db, section, pipelineId, versionNumber)`: the pipelines covered, or why not.
fn resolve_target(
    connection: &Connection,
    section: &str,
    pipeline_id: Option<&str>,
    version_number: Option<&Value>,
) -> rusqlite::Result<Result<Target, String>> {
    let none = |problem: String| Ok(Err(problem));
    let empty = || Target {
        pipeline_ids: Vec::new(),
        versions: Vec::new(),
    };
    if section != "pipelines" {
        if pipeline_id.is_some() || version_number.is_some() {
            return none(format!(
                "The {section} section has no versions to roll back to. Publish it without naming one."
            ));
        }
        return Ok(Ok(empty()));
    }
    let live: Vec<String> = list_pipelines(connection, None, false)?
        .iter()
        .filter_map(|pipeline| pipeline["id"].as_str().map(str::to_owned))
        .collect();
    let Some(pipeline_id) = pipeline_id else {
        if version_number.is_some() {
            return none(
                "Rolling back to a version means naming the pipeline it belongs to.".to_owned(),
            );
        }
        return Ok(Ok(Target {
            pipeline_ids: live,
            versions: Vec::new(),
        }));
    };
    if !live.iter().any(|id| id == pipeline_id) {
        return none("EO has no live pipeline with that id.".to_owned());
    }
    let Some(number) = version_number else {
        return Ok(Ok(Target {
            pipeline_ids: vec![pipeline_id.to_owned()],
            versions: Vec::new(),
        }));
    };
    let Some(version) = pipeline_version_by_number(connection, pipeline_id, number)? else {
        return none(format!(
            "That pipeline has no v{}.",
            crate::core::roles::template(Some(number))
        ));
    };
    Ok(Ok(Target {
        pipeline_ids: vec![pipeline_id.to_owned()],
        versions: vec![(
            pipeline_id.to_owned(),
            crate::core::store::sql::bind(&version["id"]),
            crate::core::store::sql::bind(&version["number"]),
        )],
    }))
}

/// `inFlight(db, pipelineIds)`: `{ items, devices, finishOn }`.
fn in_flight(connection: &Connection, pipeline_ids: &[String]) -> rusqlite::Result<Value> {
    let mut items: i64 = 0;
    let mut finish_on: Option<i64> = None;
    let mut finish = |number: i64| {
        finish_on = Some(finish_on.map_or(number, |known| known.max(number)));
    };
    for pipeline_id in pipeline_ids {
        let current = first(
            connection,
            "SELECT current_version_id FROM pipelines WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )?
        .and_then(|row| text(&row[0]));
        // `itemsOnOlderVersions`.
        let numbers: Vec<(String, i64)> = all(
            connection,
            "SELECT id, number FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1",
            &[bound(pipeline_id)],
        )?
        .iter()
        .filter_map(|row| Some((text(&row[0])?, integer(&row[1]))))
        .collect();
        for row in all(
            connection,
            "SELECT pipeline_version_id, count(*) FROM items WHERE (items.pipeline_id = ?1 AND items.archived_at IS NULL) \
             GROUP BY items.pipeline_version_id",
            &[bound(pipeline_id)],
        )? {
            let Some(version_id) = text(&row[0]) else {
                continue;
            };
            if current.as_deref() == Some(version_id.as_str()) {
                continue;
            }
            let Some((_, number)) = numbers.iter().find(|(id, _)| *id == version_id) else {
                continue;
            };
            items += integer(&row[1]);
            finish(*number);
        }
        // The version everything standing here keeps (`currentVersion`, `itemsOnVersion`).
        if let Some(current) = &current
            && let Some((_, number)) = numbers.iter().find(|(id, _)| id == current)
        {
            let on_current = first(
                connection,
                "SELECT count(*) FROM items WHERE (items.pipeline_id = ?1 AND items.pipeline_version_id = ?2 AND items.archived_at IS NULL)",
                &[bound(pipeline_id), bound(current)],
            )?
            .map_or(0, |row| integer(&row[0]));
            if on_current > 0 {
                items += on_current;
                finish(*number);
            }
        }
    }
    // `listDevices(db).filter((device) => device.revokedAt === null).length`.
    let devices = first(
        connection,
        "SELECT count(*) FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.revoked_at IS NULL",
        &[],
    )?
    .map_or(0, |row| integer(&row[0]));
    Ok(json!({ "items": items, "devices": devices, "finishOn": finish_on }))
}

fn integer(value: &Sql) -> i64 {
    match value {
        Sql::Integer(number) => *number,
        #[allow(clippy::cast_possible_truncation)]
        Sql::Real(number) => *number as i64,
        _ => 0,
    }
}

/// `publishConfirmation(counted)`.
fn confirmation(counted: &Value) -> Outcome<String> {
    core_sections_rs::port::publish_confirmation(counted.clone()).map_err(Thrown)
}

/// `publishPreflightCommand(db, payload)`.
pub fn preflight(store: &Store, payload: &Preflight) -> Outcome<Value> {
    let refuse_with = |problem: &str| json!({ "confirmation": "", "items": 0, "devices": 0, "finishOn": null, "problem": problem });
    if store.is_replica(None) {
        return Ok(refuse_with(NOT_THE_RECORD));
    }
    if payload.section == "policy" {
        return Ok(refuse_with(POLICY_IS_PUBLISHED_ELSEWHERE));
    }
    let counted = store.read(|connection| {
        Ok(
            match resolve_target(
                connection,
                &payload.section,
                payload.pipeline_id.as_deref(),
                payload.version_number.as_ref(),
            )? {
                Err(problem) => Err(problem),
                Ok(target) => Ok(in_flight(connection, &target.pipeline_ids)?),
            },
        )
    })?;
    let counted = match counted {
        Err(problem) => return Ok(refuse_with(&problem)),
        Ok(counted) => counted,
    };
    let said = confirmation(&counted)?;
    Ok(json!({
        "items": counted["items"],
        "devices": counted["devices"],
        "finishOn": counted["finishOn"],
        "confirmation": said,
        "problem": null,
    }))
}

/// `publishSectionCommand(db, payload)`, without the push its handler makes.
pub fn publish(store: &Store, payload: &Publish) -> Outcome<Published> {
    let refuse_with =
        |problem: &str| json!({ "published": [], "confirmation": "", "problem": problem });
    if store.is_replica(None) {
        return Ok(Published::Answer(refuse_with(NOT_THE_RECORD)));
    }
    let caller = store.read(|connection| acting_caller(connection, &payload.acting))?;
    let resolved = store.read(|connection| {
        Ok(
            match resolve_target(
                connection,
                &payload.section,
                payload.pipeline_id.as_deref(),
                payload.version_number.as_ref(),
            )? {
                Err(problem) => Err(problem),
                // Before anything is written, so the sentence afterwards is the one before.
                Ok(target) => {
                    let counted = in_flight(connection, &target.pipeline_ids)?;
                    Ok((target, counted))
                }
            },
        )
    })?;
    let (target, counted) = match resolved {
        Err(problem) => return Ok(Published::Answer(refuse_with(&problem))),
        Ok(resolved) => resolved,
    };
    let at = store.now();
    let person = caller.person.unwrap_or(Value::Null);
    let by = |key: &str| person.get(key).cloned().unwrap_or(Value::Null);
    let (published_by, published_by_name) = (by("id"), by("name"));

    if payload.section == "policy" {
        return Ok(Published::Answer(refuse_with(
            POLICY_IS_PUBLISHED_ELSEWHERE,
        )));
    }
    if payload.section != "pipelines" {
        // What the section is as it stands, frozen into the row: the connectors section has
        // nothing of its own to carry (`sectionDocument` answers null).
        let document = match payload.section.as_str() {
            "agents" => match store.read(agents_document)? {
                Some(document) => document,
                None => return Ok(Published::HandBack),
            },
            "packs" => store.read(packs_document)?,
            _ => Value::Null,
        };
        let row = publish_section(
            store,
            &json!({
                "section": payload.section,
                "publishedAt": at,
                "document": document,
                "publishedBy": published_by,
                "publishedByName": published_by_name,
            }),
        )?;
        // The projects' own agents are not in the document — they travel with their project — so
        // publishing agents offers them again on the sync (`touchProjectAgents`).
        if payload.section == "agents" {
            store.write(|connection| {
                connection.execute(
                    "UPDATE agents SET updated_at = ?1 WHERE agents.project_id IS NOT NULL",
                    [at],
                )
            })?;
        }
        return Ok(Published::Answer(json!({
            "published": [row],
            "confirmation": confirmation(&counted)?,
            "problem": null,
        })));
    }

    // The modules its `module` steps run travel here, because nothing else carries them.
    let modules = pipelines_document(store)?;
    let mut published = Vec::new();
    for pipeline_id in &target.pipeline_ids {
        if let Some((_, version_id, number)) = target
            .versions
            .iter()
            .find(|(named, _, _)| named == pipeline_id)
        {
            let restored = store.write(|connection| {
                crate::ported::pipelines_writes::restore_version(
                    connection,
                    store.writer().as_ref(),
                    at,
                    pipeline_id,
                    version_id,
                    number,
                )
            })?;
            if let Some(problem) = restored {
                return Ok(Published::Answer(refuse_with(&problem)));
            }
        }
        let version = store.write(|connection| {
            crate::core::jobs::versions::ensure_current_version(
                connection,
                &Minted(store.writer()),
                store.now(),
                pipeline_id,
            )
        })?;
        let (version_id, version_number) = version.map_or((Value::Null, Value::Null), |version| {
            (js(&version.id), js(&version.number))
        });
        published.push(publish_section(
            store,
            &json!({
                "section": "pipelines",
                "subjectId": pipeline_id,
                "versionId": version_id,
                "versionNumber": version_number,
                "publishedAt": at,
                "document": modules,
                "publishedBy": published_by,
                "publishedByName": published_by_name,
            }),
        )?);
    }
    Ok(Published::Answer(json!({
        "published": published,
        "confirmation": confirmation(&counted)?,
        "problem": null,
    })))
}

/// The writer's ids, as the version functions take them.
struct Minted<'a>(&'a crate::ported::write::Writer);

impl crate::core::ids::Ids for Minted<'_> {
    fn new_id(&self) -> String {
        self.0.new_id()
    }
}

/// `sectionDocument(db, "pipelines")`: every module, archived ones too, by slug, each with its
/// test cases and its kept versions (EO-355, EO-772), as `SectionDocumentSchema` leaves them.
pub fn pipelines_document(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        let mut modules = Vec::new();
        for row in all(
            connection,
            "SELECT id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, \
             updated_at, archived_at FROM modules ORDER BY modules.slug ASC",
            &[],
        )? {
            let module_id = text(&row[0]).unwrap_or_default();
            let tests = live_tests(connection, &module_id)?;
            let versions = all(
                connection,
                "SELECT id, number, name, description, code, manifest, tests, approved_at, created_at FROM module_versions \
                 WHERE module_versions.module_id = ?1 ORDER BY module_versions.number ASC",
                &[bound(&module_id)],
            )?;
            let newest = versions.last().and_then(|version| text(&version[0]));
            let mut published_versions = Vec::new();
            for version in &versions {
                let current = text(&version[0]) == newest;
                let kept = if current {
                    tests.clone()
                } else {
                    version_tests(&json_column(&version[6], "module_versions.tests")?)?
                };
                // `PublishedModuleVersionSchema`'s order.
                published_versions.push(json!({
                    "number": js(&version[1]),
                    "name": js(&version[2]),
                    "description": js(&version[3]),
                    "code": js(&version[4]),
                    "manifest": manifest(&json_column(&version[5], "module_versions.manifest")?)?,
                    "tests": kept,
                    "approvedAt": js(&version[7]),
                    "createdAt": js(&version[8]),
                    "id": js(&version[0]),
                }));
            }
            modules.push(json!({
                "id": js(&row[0]),
                "slug": js(&row[1]),
                "name": js(&row[2]),
                "description": js(&row[3]),
                "code": js(&row[4]),
                "manifest": manifest(&json_column(&row[5], "modules.manifest")?)?,
                "originalScript": js(&row[6]),
                "source": js(&row[7]),
                "approvedAt": js(&row[8]),
                "createdAt": js(&row[9]),
                "updatedAt": js(&row[10]),
                "archivedAt": js(&row[11]),
                "dryRunAt": null,
                "tests": tests,
                "versions": published_versions,
            }));
        }
        Ok(json!({ "agents": [], "skills": [], "modules": modules }))
    })
}

/// `sectionDocument(db, "agents")`: the installation's agents (not a project's), each as
/// `publishedAgent` writes it and `PublishedAgentSchema` reads it. `None` where that parse would
/// throw.
fn agents_document(connection: &Connection) -> rusqlite::Result<Option<Value>> {
    let mut agents = Vec::new();
    for agent in crate::core::repo::agents::list_agents(connection)? {
        if !agent["projectId"].is_null() {
            continue;
        }
        let id = agent["id"].as_str().unwrap_or_default();
        let attached = crate::core::record::configuration::get_agent_attachments(connection, id)?;
        // `revisionOf(db, id)`.
        let revision = first(
            connection,
            "SELECT revision FROM agents WHERE agents.id = ?1",
            &[bound(id)],
        )?
        .map_or(Value::Null, |row| js(&row[0]));
        let published = json!({
            "id": agent["id"],
            "name": agent["name"],
            "role": agent["role"],
            "instructions": agent["instructions"],
            "config": agent["config"],
            "enabled": agent["enabled"],
            "archivedAt": agent["archivedAt"],
            "deletedAt": agent["deletedAt"],
            "recommendedProvider": agent["provider"],
            "recommendedModel": agent["model"],
            "mcpServerIds": attached["mcpServerIds"],
            "skillIds": attached["skillIds"],
            "revision": if revision.is_null() { json!(0) } else { revision },
        });
        match crate::core::record::configuration::published_agent(&published) {
            Some(published) => agents.push(published),
            None => return Ok(None),
        }
    }
    Ok(Some(
        json!({ "agents": agents, "skills": [], "modules": [] }),
    ))
}

/// `sectionDocument(db, "packs")`: every skill, archived ones included, each as `skillCopyOf`
/// writes it — with its reported versions, oldest first.
fn packs_document(connection: &Connection) -> rusqlite::Result<Value> {
    let mut skills = Vec::new();
    for mut skill in crate::core::repo::skills::list_skills(connection, true)? {
        let id = skill["id"].as_str().unwrap_or_default().to_owned();
        let mut versions: Vec<Value> =
            crate::core::repo::skills::list_skill_versions(connection, &id)?
                .into_iter()
                .filter(|version| !version["report"].is_null())
                .collect();
        versions.reverse();
        if let Value::Object(fields) = &mut skill {
            fields.insert("versions".into(), Value::Array(versions));
        }
        skills.push(skill);
    }
    Ok(json!({ "agents": [], "skills": skills, "modules": [] }))
}

/// `liveTests(db, moduleId)`: a module's cases now, oldest first, as a version keeps them.
fn live_tests(connection: &Connection, module_id: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT id, description, source, created_at, updated_at FROM module_tests \
         WHERE module_tests.module_id = ?1 ORDER BY module_tests.created_at ASC, module_tests.id ASC",
        &[bound(module_id)],
    )?
    .iter()
    .map(|row| {
        json!({
            "id": js(&row[0]),
            "description": js(&row[1]),
            "source": js(&row[2]),
            "createdAt": js(&row[3]),
            "updatedAt": js(&row[4]),
        })
    })
    .collect())
}

/// `ModuleVersionTestSchema` over an older version's stored cases: each one's five fields.
fn version_tests(stored: &Value) -> rusqlite::Result<Vec<Value>> {
    let Some(cases) = stored.as_array() else {
        return Err(refuse("a module version's tests are not a list"));
    };
    cases
        .iter()
        .map(|case| {
            let string = |key: &str| case.get(key).filter(|value| value.is_string()).cloned();
            let number = |key: &str| case.get(key).filter(|value| value.is_number()).cloned();
            match (
                string("id"),
                string("description"),
                string("source"),
                number("createdAt"),
                number("updatedAt"),
            ) {
                (Some(id), Some(description), Some(source), Some(created), Some(updated)) => {
                    Ok(json!({
                        "id": id,
                        "description": description,
                        "source": source,
                        "createdAt": created,
                        "updatedAt": updated,
                    }))
                }
                _ => Err(refuse("a module version's test is not one")),
            }
        })
        .collect()
}

/// `ModuleManifestSchema.parse(manifest)`: the manifest with its defaults, or the throw.
fn manifest(stored: &Value) -> rusqlite::Result<Value> {
    crate::core::roles::module_manifest::parse(stored).map_err(|issues| {
        refuse(format!(
            "a module's manifest does not parse: {}",
            issues
                .iter()
                .map(|issue| issue.message.clone())
                .collect::<Vec<_>>()
                .join("; ")
        ))
    })
}
