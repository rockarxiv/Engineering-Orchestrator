//! The gallery's channels (W8 C6, `ipc/galleryCommands.ts` over `gallery/`): the cards, Preview,
//! "Use this", the needs check read again, and the buttons on its red lines — a role staffed, the
//! assistant switched on, a folder or a repository attached.
//!
//! On the core's store, with the bundled set read off the disk B2's template passes read, the
//! index fetched, and the cards the gallery last listed held here as `gallery/session.ts` holds
//! them. What a pack contributes (whether a step opens pull requests, the forge CLI's lines) is
//! asked of the registry and of the pack's `forge.needs`, never named (invariant 13).
//!
//! A document carrying modules, entry rules or briefs is imported here as a dropped-in file is
//! (W8 LB-2), and Use this on an installation that already holds the template's pipeline adopts it
//! (`pipelineAlreadyHere`, `adoptPipeline`, `adoptTemplateBoards`, the boards it lacks made by
//! nobody). `suggestions:detail` is answered here too, its needs being the gallery's lines.
//!
//! On a desktop signed in to an organisation, a role slot is given to one of its people, off the
//! list its record answers (or the last one it gave), and a colleague this database has no row
//! for is written under the record's own id with the install (W8 LE-2).
//!
//! Handed back to the backend whole, where this does not judge it: what the import itself hands
//! back (a schema or a definition's fields the core's judge does not read, W8 LD-3); a binding
//! the organisation's policy cannot be read for; a job whose creation is the backend's; and
//! `gallery:openFirstItemChat` where the core does not hold the assistant's room, whose chat view
//! it is (answered here where it does, W8 LC-1). A token the backend never
//! listed would be refused there as republished, so a bundled template's token, which names the
//! same document by slug, is dropped from what is handed back.

pub mod import;
pub mod needs;
pub mod preflight;
pub mod templates;
pub mod using;

use std::path::PathBuf;
use std::rc::{Rc, Weak};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use self::needs::{
    GIT_WORKTREE_KIND, assistant_row, bound, dispatchable, first_job, forge_card_need, held,
    installed_steps_of_kind, opens_pull_requests, project_needs, workspace_problem,
};
use self::preflight::{kind_candidates, kind_choices, preflight};
use self::templates::{Session, Template};
use self::using::{FOLDER_KIND, Previewed, UseInput, Used};
use super::checks::Checked;
use crate::core::actor::Core;
use crate::core::repo::agents::list_agents;
use crate::core::repo::projects::{get_project, project_workspace_list};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::{LocalFuture, Pack};
use crate::ported::agents_writes::js_stringify;
use crate::ported::{expected, object};

/// The channels this part answers.
pub const CHANNELS: [&str; 9] = [
    "gallery:list",
    "gallery:needs",
    "gallery:preview",
    "gallery:use",
    "gallery:attachWorkspace",
    "gallery:staffAssistant",
    "gallery:staffRole",
    "gallery:openFirstItemChat",
    // What an admin reviewing a suggestion is shown (W8 LB-2): its needs are the gallery's lines,
    // drawn from the same preflight on the same machine.
    "suggestions:detail",
];

/// `LOCAL_PERSON_ID` (`packages/core`): the person a solo desktop is.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// The managed backends, in `RUNTIMES`' order.
const RUNTIMES: [&str; 2] = ["claude", "codex"];

// ── Seams ────────────────────────────────────────────────────────────

/// What the gallery asks of the machine: which backends are signed in, where the bundled set is,
/// and the index's body.
pub trait Seams {
    /// `signedInBackends(runtimes)`.
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>>;
    /// `ResourcePaths.gallery`.
    fn directory(&self) -> Outcome<PathBuf>;
    /// `fetchedTemplates`' request: the index's JSON, or none for any failure.
    fn fetch_index(&self, url: String) -> LocalFuture<Option<Value>>;
    /// `listPeopleCommand(db, { managed })` where `context.managed?.client()` is not null: the
    /// organisation's list as the record this desktop is signed in to answers `people:list`
    /// (`{ people, groups, fromServer }`), or `None` where it is signed in to none. The device
    /// record the core's supervisor installed on this thread, by default (W8 LE-2).
    fn organisation_people(&self, store: &Rc<Store>) -> LocalFuture<Outcome<Option<Value>>> {
        let store = Rc::clone(store);
        Box::pin(async move {
            if !organisation(&store)? {
                return Ok(None);
            }
            let Some(identity) = crate::core::channels::identity::Identity::installed(store) else {
                return Ok(None);
            };
            crate::core::channels::identity::people::list_people_command(&identity)
                .await
                .map(Some)
        })
    }
}

/// No seams: each fails naming what it was asked.
pub struct Unwired;

impl Seams for Unwired {
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        Box::pin(std::future::ready(Err(Thrown(
            "gallery.signedInBackends is not wired on this core".into(),
        ))))
    }
    fn directory(&self) -> Outcome<PathBuf> {
        Err(Thrown("gallery.directory is not wired on this core".into()))
    }
    fn fetch_index(&self, url: String) -> LocalFuture<Option<Value>> {
        panic!("gallery.fetchIndex({url}) is not wired on this core")
    }
}

/// The seams answered by the core's runtimes, the development tree's gallery and the network.
pub struct OnTheCore(pub Weak<Core>);

impl Seams for OnTheCore {
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        let core = self.0.clone();
        Box::pin(async move {
            let mut signed_in = Vec::new();
            for provider in RUNTIMES {
                let Some(core) = core.upgrade() else {
                    return Err(Thrown("EO's core has stopped".into()));
                };
                let asked = core.call("core.runtimes.status", json!({ "provider": provider }));
                drop(core);
                let status = asked.await.map_err(Thrown)?;
                if status["runtime"]["auth"]["state"] == "signed_in" {
                    signed_in.push(provider.to_owned());
                }
            }
            Ok(signed_in)
        })
    }
    fn directory(&self) -> Outcome<PathBuf> {
        Ok(crate::resources::gallery_dir())
    }
    fn fetch_index(&self, url: String) -> LocalFuture<Option<Value>> {
        Box::pin(templates::fetch_index(url))
    }
}

/// What lives as long as the core: the seams and the cards last listed.
pub struct Held {
    pub seams: Rc<dyn Seams>,
    pub session: Session,
    /// The template history this build ships, read once and on first use (`templateHistory()`
    /// in `registerAllHandlers`, W8 LA-2): a pipeline's head reads titles and notes from it.
    history: std::cell::OnceCell<Rc<crate::core::boot::templates::history::TemplateHistory>>,
}

impl Held {
    pub fn new(seams: Rc<dyn Seams>) -> Self {
        Self {
            seams,
            session: Session::default(),
            history: std::cell::OnceCell::new(),
        }
    }

    /// `loadTemplateHistory(resources.galleryDirectory)`, once.
    pub fn template_history(
        &self,
    ) -> Outcome<Rc<crate::core::boot::templates::history::TemplateHistory>> {
        if let Some(history) = self.history.get() {
            return Ok(Rc::clone(history));
        }
        let directory = self.seams.directory()?;
        let history =
            Rc::new(crate::core::boot::templates::history::load_template_history(&directory));
        Ok(Rc::clone(self.history.get_or_init(|| history)))
    }
}

impl Default for Held {
    fn default() -> Self {
        Self::new(Rc::new(Unwired))
    }
}

/// The gallery for one call: the store, the pack, the module catalogue (the secrets a module's
/// needs are read against) and what is held.
#[derive(Clone)]
pub struct Gallery {
    pub store: Rc<Store>,
    pub pack: Rc<dyn Pack>,
    pub modules: Rc<super::modules::Modules>,
    pub held: Rc<Held>,
}

/// What a channel came to.
pub enum Answered {
    /// The `IpcResult` envelope.
    Envelope(Value),
    /// The backend's to answer, with this payload.
    HandBack(Option<Value>),
}

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

fn fault(error: crate::ported::workspaces::Fault) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(error.0.into())
}

// ── Payloads ─────────────────────────────────────────────────────────

/// `z.string()`, with `.min(1)` where `nonempty`.
fn string(
    fields: &Map<String, Value>,
    key: &str,
    nonempty: bool,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => {
            if nonempty && text.is_empty() {
                issues.push("Too small: expected string to have >=1 characters".into());
                return None;
            }
            Some(text.clone())
        }
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().optional()`.
fn optional(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        None => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().nullable()`.
fn nullable(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.record(z.string(), z.string())`, absent as `None`.
fn record(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<Map<String, Value>>> {
    match fields.get(key) {
        None => Some(None),
        Some(Value::Object(entries)) => {
            let mut fine = true;
            for value in entries.values() {
                if !value.is_string() {
                    issues.push(expected("string", Some(value)));
                    fine = false;
                }
            }
            fine.then(|| Some(entries.clone()))
        }
        other => {
            issues.push(expected("record", other));
            None
        }
    }
}

fn done<T>(value: Option<T>, issues: Vec<String>) -> Checked<T> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `{ slug: min(1), token? }`.
struct Named {
    slug: String,
    token: Option<String>,
}

fn named(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Named> {
    let slug = string(fields, "slug", true, issues);
    let token = optional(fields, "token", issues);
    Some(Named {
        slug: slug?,
        token: token?,
    })
}

struct UsePayload {
    named: Named,
    answers: Map<String, Value>,
    role_slots: Map<String, Value>,
    project_name: Option<String>,
    project_id: Option<String>,
    agents: Map<String, Value>,
}

fn use_payload(payload: Option<&Value>) -> Checked<UsePayload> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let named = named(fields, &mut issues);
    let answers = record(fields, "answers", &mut issues);
    let role_slots = record(fields, "roleSlots", &mut issues);
    let project_name = optional(fields, "projectName", &mut issues);
    let project_id = optional(fields, "projectId", &mut issues);
    let agents = record(fields, "agents", &mut issues);
    let checked = (|| {
        Some(UsePayload {
            named: named?,
            answers: answers?.unwrap_or_default(),
            role_slots: role_slots?.unwrap_or_default(),
            project_name: project_name?,
            project_id: project_id?,
            agents: agents?.unwrap_or_default(),
        })
    })();
    done(checked, issues)
}

fn needs_payload(payload: Option<&Value>) -> Checked<(String, Named)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project = string(fields, "projectId", false, &mut issues);
    let named = named(fields, &mut issues);
    done(project.zip(named), issues)
}

struct StaffRole {
    named: Named,
    role: String,
    project_id: Option<String>,
    backend: Option<String>,
}

fn staff_role_payload(payload: Option<&Value>) -> Checked<StaffRole> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let named = named(fields, &mut issues);
    let role = string(fields, "role", true, &mut issues);
    let project_id = optional(fields, "projectId", &mut issues);
    let backend = optional(fields, "backend", &mut issues);
    let checked = (|| {
        Some(StaffRole {
            named: named?,
            role: role?,
            project_id: project_id?,
            backend: backend?,
        })
    })();
    done(checked, issues)
}

fn attach_payload(payload: Option<&Value>) -> Checked<(String, String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project = string(fields, "projectId", false, &mut issues);
    let path = string(fields, "path", true, &mut issues);
    let git = match fields.get("kind") {
        Some(Value::String(kind)) if kind == "git" => Some(true),
        Some(Value::String(kind)) if kind == "folder" => Some(false),
        _ => {
            issues.push("Invalid option: expected one of \"folder\"|\"git\"".into());
            None
        }
    };
    let checked = (|| Some((project?, path?, git?)))();
    done(checked, issues)
}

fn backend_payload(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let backend = string(fields, "backend", true, &mut issues);
    done(backend, issues)
}

/// `gallery:openFirstItemChat`'s payload: the project, the board `gallery:use` answered with, and
/// the template.
struct FirstItem {
    project: String,
    pipeline: Option<String>,
    named: Named,
}

fn first_item_payload(payload: Option<&Value>) -> Checked<FirstItem> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project = string(fields, "projectId", false, &mut issues);
    let named = named(fields, &mut issues);
    let pipeline = nullable(fields, "pipelineId", &mut issues);
    let first = project
        .zip(pipeline)
        .zip(named)
        .map(|((project, pipeline), named)| FirstItem {
            project,
            pipeline,
            named,
        });
    done(first, issues)
}

// ── Answering ────────────────────────────────────────────────────────

/// `channel`'s answer to `payload`, or `None` for a channel this part does not hold.
pub fn answer_later(
    gallery: Gallery,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Answered>> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    let channel = channel.to_owned();
    let payload = payload.cloned();
    Some(Box::pin(async move {
        let raw = payload.clone();
        let answered = match channel.as_str() {
            "gallery:list" => match crate::ported::check_void(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok(()) => Ok(gallery.list().await),
            },
            "gallery:preview" => match object(payload.as_ref()).and_then(|fields| {
                let mut issues = Vec::new();
                let named = named(fields, &mut issues);
                done(named, issues)
            }) {
                Err(issues) => Err(issues),
                Ok(named) => Ok(gallery.preview(&named).await),
            },
            "gallery:use" => match use_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok(input) => Ok(gallery.use_template(&input).await),
            },
            "gallery:needs" => match needs_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok((project, named)) => Ok(gallery.needs(&project, &named).await),
            },
            "gallery:staffRole" => match staff_role_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok(input) => Ok(gallery.staff_role(&input).await),
            },
            "gallery:staffAssistant" => match backend_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok(backend) => Ok(gallery.staff_assistant(&backend).await),
            },
            "gallery:attachWorkspace" => match attach_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok((project, path, git)) => Ok(gallery
                    .attach_workspace(&project, &path, git)
                    .await
                    .map(Some)),
            },
            "suggestions:detail" => match object(payload.as_ref()).and_then(|fields| {
                let mut issues = Vec::new();
                let item = string(fields, "itemId", false, &mut issues);
                done(item, issues)
            }) {
                Err(issues) => Err(issues),
                Ok(item) => Ok(gallery.suggestion(&item).await.map(Some)),
            },
            // The chat view is the assistant room's: answered where the core holds the room,
            // and by the backend where it does not.
            _ => match first_item_payload(payload.as_ref()) {
                Err(issues) => Err(issues),
                Ok(first) => Ok(gallery.open_first_item_chat(&first).await),
            },
        };
        match answered {
            Err(issues) => Answered::Envelope(crate::ported::refused(&channel, issues)),
            Ok(Err(Thrown(error))) => Answered::Envelope(super::internal_error(&channel, &error)),
            Ok(Ok(Some(answer))) => {
                gallery.pushed(&channel, &answer);
                Answered::Envelope(crate::ported::ok(answer))
            }
            Ok(Ok(None)) => Answered::HandBack(gallery.handed_back(raw)),
        }
    }))
}

/// A missing template's sentence (`missing(slug, token)`).
fn missing(named: &Named) -> String {
    match named.token.as_deref() {
        Some(token) if !token.is_empty() => format!(
            "\"{}\" has been published again since you opened it, so EO is no longer holding the version you were looking at. Go back and choose it again.",
            named.slug
        ),
        _ => format!("EO has no template called \"{}\".", named.slug),
    }
}

/// Said when a chosen colleague cannot be named because the organisation could not be asked
/// (`ORGANISATION_UNREACHABLE`). Nothing is created.
const ORGANISATION_UNREACHABLE: &str = "EO could not reach your organisation just now, so it cannot say who you chose for a role. Nothing was created; try again in a moment.";

/// `rolePeople`'s answer.
struct RolePeople {
    solo: bool,
    people: Vec<Value>,
    organisation: bool,
    reached: bool,
}

/// Whether this desktop is signed in to an organisation (`context.managed?.client() != null`).
fn organisation(store: &Rc<Store>) -> Outcome<bool> {
    let Some(record) = crate::core::record::device_record::installed() else {
        return Ok(false);
    };
    Ok(crate::core::record::session::client(store, &record.session())?.is_some())
}

/// `GalleryBlankViewSchema`, `GalleryRoleSlotViewSchema`, `GalleryStepViewSchema`: the keys each
/// keeps, in its order.
fn picked(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|key| {
                (
                    (*key).to_owned(),
                    value.get(*key).cloned().unwrap_or(Value::Null),
                )
            })
            .collect(),
    )
}

const BLANK_KEYS: [&str; 8] = [
    "key",
    "kind",
    "label",
    "help",
    "required",
    "default",
    "valueType",
    "connector",
];

fn agent_text<'a>(agent: &'a Value, key: &str) -> &'a str {
    agent[key].as_str().unwrap_or_default()
}

/// `basename(path) || path`, as Node's `path.basename` reads a path here (win32's on Windows).
fn basename_or(path: &str) -> String {
    if cfg!(windows) {
        let name = crate::node_path::win32::basename(path);
        return if name.is_empty() {
            path.to_owned()
        } else {
            name.to_owned()
        };
    }
    let trimmed = path.trim_end_matches('/');
    let name = trimmed.rsplit('/').next().unwrap_or_default();
    if name.is_empty() {
        path.to_owned()
    } else {
        name.to_owned()
    }
}

impl Gallery {
    /// The handler's push for an answer that changed something.
    fn pushed(&self, channel: &str, answer: &Value) {
        let changed = match channel {
            "gallery:use" => answer["problem"].is_null(),
            "gallery:staffRole" | "gallery:attachWorkspace" | "gallery:staffAssistant" => {
                answer["ok"] == Value::Bool(true)
            }
            // Pushed like New chat: it changes which chat the room shows.
            "gallery:openFirstItemChat" => {
                if !answer["conversation"].is_null() {
                    self.store.push("items:changed", json!({}));
                }
                false
            }
            _ => false,
        };
        if changed {
            self.store.push("config:changed", json!({}));
        }
    }

    /// What is handed back: a bundled template's token dropped, since the backend never listed it
    /// and finds the same document by slug.
    fn handed_back(&self, payload: Option<Value>) -> Option<Value> {
        let mut payload = payload?;
        let bundled = payload["token"]
            .as_str()
            .and_then(|token| self.held.session.by_token(token))
            .is_some_and(|template| template.bundled);
        if bundled && let Some(fields) = payload.as_object_mut() {
            fields.remove("token");
        }
        Some(payload)
    }

    /// `listGalleryTemplates(context)`: the bundled set, then the index's.
    async fn listed(&self) -> Outcome<Vec<Template>> {
        let directory = self.held.seams.directory()?;
        let bundled = templates::bundled_templates(&directory);
        let url = templates::GALLERY_INDEX_URL.to_owned();
        let body = self.held.seams.fetch_index(url.clone()).await;
        Ok(templates::listed(
            bundled,
            templates::fetched_templates(&url, body.as_ref()),
        ))
    }

    /// `find(context, slug, token)`.
    async fn find(&self, named: &Named) -> Outcome<Option<Template>> {
        if let Some(token) = named.token.as_deref().filter(|token| !token.is_empty()) {
            return Ok(self.held.session.by_token(token));
        }
        if let Some(listed) = self.held.session.listed(&named.slug) {
            return Ok(Some(listed));
        }
        let directory = self.held.seams.directory()?;
        if let Some(bundled) = templates::bundled_templates(&directory)
            .into_iter()
            .find(|template| template.slug == named.slug)
        {
            return Ok(Some(bundled));
        }
        Ok(self
            .listed()
            .await?
            .into_iter()
            .find(|template| template.slug == named.slug))
    }

    /// `rolePeople(db, context)`: who a role slot may be given to. On a desktop signed in to an
    /// organisation, its list (the last one it gave, where it could not be asked, and never solo);
    /// otherwise this machine's rows, and none in solo mode.
    async fn role_people(&self) -> Outcome<RolePeople> {
        if let Some(list) = self.held.seams.organisation_people(&self.store).await? {
            if list["fromServer"] == true {
                let people = list["people"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|person| json!({ "id": person["id"], "name": person["name"] }))
                    .collect();
                return Ok(RolePeople {
                    solo: false,
                    people,
                    organisation: true,
                    reached: true,
                });
            }
            let people = self.store.read(|connection| {
                crate::core::channels::identity::people::remembered_organisation_people(connection)
            })?;
            return Ok(RolePeople {
                solo: false,
                people,
                organisation: true,
                reached: false,
            });
        }
        let solo = self.solo()?;
        let people = if solo {
            Vec::new()
        } else {
            self.store.read(|connection| {
                let mut statement =
                    connection.prepare("SELECT id, name FROM people ORDER BY created_at, id")?;
                let rows = statement.query_map([], |row| {
                    Ok(json!({ "id": row.get::<_, String>(0)?, "name": row.get::<_, String>(1)? }))
                })?;
                rows.collect::<rusqlite::Result<Vec<Value>>>()
            })?
        };
        Ok(RolePeople {
            solo,
            people,
            organisation: false,
            reached: true,
        })
    }

    /// `gallery:list`.
    async fn list(&self) -> Outcome<Option<Value>> {
        let templates = self.listed().await?;
        self.held.session.remember(&templates);
        let RolePeople { solo, people, .. } = self.role_people().await?;
        let mut cards = Vec::new();
        for template in &templates {
            cards.push(self.card_of(template, solo)?);
        }
        let project = self.store.read(|connection| {
            let Some(id) = using::template_target_project_id(connection)? else {
                return Ok(Value::Null);
            };
            Ok(get_project(connection, &id)?.map_or(
                Value::Null,
                |project| json!({ "id": project["id"], "name": project["name"] }),
            ))
        })?;
        Ok(Some(json!({
            "templates": cards,
            "fetched": templates.iter().any(|template| !template.bundled),
            "people": people,
            "project": project,
        })))
    }

    /// `isSoloMode(db)`.
    fn solo(&self) -> Outcome<bool> {
        let count: i64 = self.store.read(|connection| {
            connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))
        })?;
        Ok(count <= 1)
    }

    /// `cardOf(db, template, context, solo)`.
    fn card_of(&self, template: &Template, solo: bool) -> Outcome<Value> {
        let document = &template.document;
        let (preflight, choices) = self.store.read(|connection| {
            let active = crate::ported::items::active_project_id(connection);
            let target = using::template_target_project_id(connection)?;
            Ok((
                active.map(|active| {
                    preflight(connection, &self.modules, document, active.as_deref(), None)
                }),
                kind_choices(connection, document, target.as_deref()),
            ))
        })?;
        let preflight = preflight.map_err(Thrown)??;
        let mut needs = Vec::new();
        for need in needs::gallery_needs(&preflight, forge_card_need(document)?, &[])? {
            needs.push(held(&need));
        }
        let steps: Vec<Value> = desktop_gallery_rs::port::gallery_steps(document.clone())
            .map_err(thrown)?
            .iter()
            .map(|step| picked(step, &["id", "name", "type", "isTerminal"]))
            .collect();
        Ok(json!({
            "slug": template.slug,
            "token": template.token,
            "title": template.title,
            "description": template.description,
            "version": template.version,
            "source": template.source,
            "bundled": template.bundled,
            "pipelineName": document["pipeline"]["name"],
            "steps": steps,
            "needs": needs,
            "blanks": using::gallery_blanks(document)?.iter().map(|blank| picked(blank, &BLANK_KEYS)).collect::<Vec<_>>(),
            "roleSlots": using::gallery_role_slots(document)?.iter().map(|slot| picked(slot, &["stepId", "name"])).collect::<Vec<_>>(),
            "agentChoices": choices?,
            "solo": solo,
            "previewable": !document["previewItem"].is_null()
                || document["itemTypes"].as_array().is_some_and(|types| !types.is_empty()),
        }))
    }

    /// `gallery:preview`.
    async fn preview(&self, named: &Named) -> Outcome<Option<Value>> {
        let refused = |problem: String| {
            Ok(Some(
                json!({ "itemId": null, "projectId": null, "pipelineId": null, "problem": problem }),
            ))
        };
        let Some(template) = self.find(named).await? else {
            return refused(missing(named));
        };
        match using::preview_template(&self.store, &template)? {
            Previewed::Back => Ok(None),
            Previewed::Refused(reason) => refused(reason),
            Previewed::Done {
                project_id,
                pipeline_id,
                item_id,
            } => Ok(Some(json!({
                "itemId": item_id,
                "projectId": project_id,
                "pipelineId": pipeline_id,
                "problem": null,
            }))),
        }
    }

    /// `gallery:use`.
    async fn use_template(&self, input: &UsePayload) -> Outcome<Option<Value>> {
        let refused = |problem: String| {
            Ok(Some(json!({
                "projectId": null, "pipelineId": null, "jobId": null, "needs": [], "problem": problem,
            })))
        };
        let Some(template) = self.find(&input.named).await? else {
            return refused(missing(&input.named));
        };
        let mut role_slots = input.role_slots.clone();
        // Colleagues to write a row for, with the install and rolled back with any refusal of it.
        let mut colleagues: Vec<Value> = Vec::new();
        let who = self.role_people().await?;
        if who.solo {
            for slot in using::gallery_role_slots(&template.document)? {
                if let Some(step) = slot["stepId"].as_str() {
                    role_slots.insert(step.to_owned(), json!(LOCAL_PERSON_ID));
                }
            }
        } else if who.organisation {
            // A colleague off the organisation's list may be nobody this database has a row for
            // yet: written under the record's own id, as `knowAssignee` writes an assignee. One
            // neither list names, while the organisation cannot be asked, is refused here.
            for person_id in role_slots.values() {
                let person_id = eo_js::Js::of(person_id).to_js_string();
                if crate::ported::js_trim(&person_id).is_empty()
                    || self
                        .store
                        .read(|connection| {
                            connection
                                .query_row(
                                    "SELECT 1 FROM people WHERE id = ?1",
                                    [&person_id],
                                    |_| Ok(()),
                                )
                                .optional()
                        })?
                        .is_some()
                {
                    continue;
                }
                match who.people.iter().find(|person| person["id"] == person_id) {
                    Some(colleague) => colleagues.push(colleague.clone()),
                    None if !who.reached => return refused(ORGANISATION_UNREACHABLE.into()),
                    None => {}
                }
            }
        }
        let target = match &input.project_id {
            Some(id) => Some(id.clone()),
            None => self.store.read(using::template_target_project_id)?,
        };
        if let Some(target) = &target {
            let (project, preview) = self.store.read(|connection| {
                Ok((
                    get_project(connection, target)?,
                    using::preview_project_id(connection)?,
                ))
            })?;
            if project
                .as_ref()
                .is_none_or(|project| !project["archivedAt"].is_null())
            {
                return refused("That project no longer exists.".into());
            }
            if preview.as_deref() == Some(target.as_str()) {
                return refused(
                    "A template is not added to the Preview project. Switch to one of your own projects first."
                        .into(),
                );
            }
        }
        let repository = desktop_gallery_rs::port::repository_answer(
            template.document.clone(),
            Value::Object(input.answers.clone()),
        )
        .map_err(thrown)?;
        if !repository.is_empty() {
            let mut problem = crate::ported::workspaces::repository_path_problem(&repository).await;
            if problem.is_none() && self.repository_attached(&repository)? {
                problem = Some(format!(
                    "{repository} is already attached to EO as a repository."
                ));
            }
            if let Some(problem) = problem {
                return refused(problem);
            }
            if let Some(target) = &target
                && let Some(refusal) = self.moving_refusal(target)?
            {
                return refused(refusal);
            }
        }
        let signed_in = self.held.seams.signed_in().await?;
        // The colleagues' rows and the install in one transaction (EO-767): the rows first, since
        // the install checks every role slot names a person, and a refusal takes them back too.
        let now = self.store.now();
        self.store.begin()?;
        let used = self
            .store
            .write(|connection| {
                for colleague in &colleagues {
                    crate::core::record::replica::ensure_person(
                        connection,
                        &colleague["id"],
                        &colleague["name"],
                        now,
                    )?;
                }
                Ok(())
            })
            .and_then(|()| {
                using::use_template(
                    &self.store,
                    &UseInput {
                        template: &template,
                        answers: &input.answers,
                        role_slots: &role_slots,
                        project_name: input.project_name.as_deref(),
                        project_id: target.as_deref(),
                        signed_in: &signed_in,
                        agents: &input.agents,
                    },
                )
            });
        self.store.end(matches!(used, Ok(Used::Done { .. })))?;
        let used = used?;
        let (project_id, pipeline_id, job_id) = match used {
            Used::Back => return Ok(None),
            Used::Refused(reason) => return refused(reason),
            Used::Done {
                project_id,
                pipeline_id,
                job_id,
            } => (project_id, pipeline_id, job_id),
        };
        if target.is_none() {
            using::note_first_run_project(&self.store, &project_id)?;
        }
        if !repository.is_empty() {
            self.attach_workspace(&project_id, &repository, true)
                .await?;
        }
        let needs = self
            .needs_of(&template.document, &project_id, &signed_in)
            .await?;
        Ok(Some(json!({
            "projectId": project_id,
            "pipelineId": pipeline_id,
            "jobId": job_id,
            "needs": needs,
            "problem": null,
        })))
    }

    /// `listGitWorkspaces(db).some((workspace) => workspace.config.repoPath === path)`.
    fn repository_attached(&self, path: &str) -> Outcome<bool> {
        let configs = self.store.read(|connection| {
            let mut statement =
                connection.prepare("SELECT config FROM workspaces WHERE kind = ?1")?;
            let rows = statement.query_map([GIT_WORKTREE_KIND], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<String>>>()
        })?;
        Ok(configs.iter().any(|config| {
            serde_json::from_str::<Value>(config)
                .ok()
                .is_some_and(|config| config["repoPath"] == path)
        }))
    }

    /// `isAdopting(db, id) ? movingProjectRefusal(name) : null`.
    fn moving_refusal(&self, project_id: &str) -> Outcome<Option<String>> {
        let project = self
            .store
            .read(|connection| get_project(connection, project_id))?;
        Ok(project
            .filter(|project| !project["adoptingAt"].is_null())
            .map(|project| {
                format!(
                    "\"{}\" is being moved to your organisation's record. Wait for the move to finish, then change its repositories.",
                    project["name"].as_str().unwrap_or_default()
                )
            }))
    }

    /// `needsOf(db, context, document, projectId)`.
    async fn needs_of(
        &self,
        document: &Value,
        project_id: &str,
        signed_in: &[String],
    ) -> Outcome<Vec<Value>> {
        let preflight = self.store.read(|connection| {
            Ok(preflight(
                connection,
                &self.modules,
                document,
                Some(project_id),
                Some(signed_in),
            ))
        })??;
        let forge = self.forge_needs(document, project_id).await?;
        self.store.read(|connection| {
            Ok(project_needs(
                connection, document, &preflight, project_id, signed_in, forge,
            ))
        })?
    }

    /// `suggestions:detail` (`suggestionDetailCommand`): the review's view, its needs
    /// `galleryNeeds(preflightImport(db, moduleSecrets, document, { signedInBackends }), [],
    /// signedInBackends)`.
    async fn suggestion(&self, item_id: &str) -> Outcome<Value> {
        let signed_in = self.held.seams.signed_in().await?;
        crate::core::channels::pipelines::suggestions::detail(&self.store, item_id, &|document| {
            let preflight = self.store.read(|connection| {
                Ok(preflight(
                    connection,
                    &self.modules,
                    document,
                    None,
                    Some(&signed_in),
                ))
            })??;
            Ok(Value::Array(needs::gallery_needs(
                &preflight,
                Vec::new(),
                &signed_in,
            )?))
        })
    }

    /// `forgeNeeds(db, projectId, document, detect)`: the pack's lines for the project's
    /// repositories (`forge.needs`), or the card's own line where it has none.
    async fn forge_needs(&self, document: &Value, project_id: &str) -> Outcome<Vec<Value>> {
        if !opens_pull_requests(document)? {
            return Ok(Vec::new());
        }
        let lines = self
            .pack
            .call("forge", "needs", json!({ "projectId": project_id }), None)
            .await
            .map_err(Thrown)?;
        match lines.as_array() {
            Some(lines) if !lines.is_empty() => Ok(lines.clone()),
            _ => forge_card_need(document),
        }
    }

    /// `gallery:needs`.
    async fn needs(&self, project_id: &str, named: &Named) -> Outcome<Option<Value>> {
        let Some(template) = self.find(named).await? else {
            return Ok(Some(
                json!({ "needs": [], "jobId": null, "problem": missing(named) }),
            ));
        };
        if self
            .store
            .read(|connection| get_project(connection, project_id))?
            .is_none()
        {
            return Ok(Some(
                json!({ "needs": [], "jobId": null, "problem": "That project no longer exists." }),
            ));
        }
        let job = self
            .store
            .read(|connection| Ok(first_job(connection, project_id)))??;
        let signed_in = self.held.seams.signed_in().await?;
        let needs = self
            .needs_of(&template.document, project_id, &signed_in)
            .await?;
        Ok(Some(
            json!({ "needs": needs, "jobId": job, "problem": null }),
        ))
    }

    /// `openFirstItemChatCommand(db, context, engine, payload)` (W8 LC-1): a new assistant chat
    /// whose first message is EO's brief for the template's first item, on the board `gallery:use`
    /// answered with where it is the project's, else the project's own. `None`, handed back, where
    /// the core does not hold the assistant's room.
    async fn open_first_item_chat(&self, first: &FirstItem) -> Outcome<Option<Value>> {
        let Some(view) = super::assist_view::installed() else {
            return Ok(None);
        };
        let refuse =
            |problem: String| Ok(Some(json!({ "conversation": null, "problem": problem })));
        let Some(template) = self.find(&first.named).await? else {
            return refuse(missing(&first.named));
        };
        let project_id = first.project.as_str();
        let Some(project) = self
            .store
            .read(|connection| get_project(connection, project_id))?
        else {
            return refuse("That project no longer exists.".into());
        };
        let pipelines = self.store.read(|connection| {
            crate::core::repo::pipelines::list_pipelines(
                connection,
                Some(&json!(project_id)),
                false,
            )
        })?;
        let named = first.pipeline.as_deref().and_then(|wanted| {
            pipelines
                .iter()
                .find(|pipeline| pipeline["id"].as_str() == Some(wanted))
        });
        let Some(pipeline) = named
            .or_else(|| {
                pipelines
                    .iter()
                    .find(|candidate| candidate["projectId"].as_str() == Some(project_id))
            })
            .or_else(|| pipelines.first())
        else {
            return refuse("That project has no pipeline to file work on.".into());
        };
        let about = match &template.document["template"] {
            Value::Null => json!({ "title": template.title, "description": template.description }),
            given => given.clone(),
        };
        let brief = desktop_gallery_rs::port::first_item_brief(json!({
            "template": about,
            "project": { "id": project["id"], "name": project["name"] },
            "pipeline": { "id": pipeline["id"], "name": pipeline["name"] },
        }))
        .map_err(thrown)?;
        let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
        super::assist_publish::open_briefed_assist(&view, project_id, pipeline_id, &brief).map(Some)
    }

    /// `updateAgent(db, id, { provider, model, enabled: true })`.
    fn bind_agent(&self, agent_id: &str, backend: &str, model: &Value) -> Outcome<()> {
        let now = self.store.now();
        self.store.write(|connection| {
            connection.execute(
                "UPDATE agents SET provider = ?1, model = ?2, enabled = 1, updated_at = ?3, \
                 revision = revision + 1 WHERE id = ?4",
                rusqlite::params![backend, model.as_str(), now, agent_id],
            )?;
            Ok(())
        })
    }

    /// `gallery:staffRole`.
    async fn staff_role(&self, input: &StaffRole) -> Outcome<Option<Value>> {
        let refused = |problem: String, locked: Value| {
            Ok(Some(
                json!({ "ok": false, "problem": problem, "locked": locked }),
            ))
        };
        let staffed = || Ok(Some(json!({ "ok": true, "problem": null, "locked": null })));
        let Some(template) = self.find(&input.named).await? else {
            return refused(missing(&input.named), Value::Null);
        };
        let document = &template.document;
        let carried = preflight::role_of(document, &input.role).cloned();
        let recommended = carried
            .as_ref()
            .and_then(|role| role["backend"].as_str())
            .map(str::to_owned);
        let signed_in = self.held.seams.signed_in().await?;
        let has = |backend: &str| signed_in.iter().any(|held| held == backend);
        let backend = match (&input.backend, &recommended) {
            (Some(asked), _) if has(asked) => Some(asked.clone()),
            (_, Some(recommended)) if has(recommended) => Some(recommended.clone()),
            _ => signed_in.first().cloned(),
        };
        let Some(backend) = backend else {
            return refused(
                "Nothing on this machine is signed in, so there is no backend to point an agent at. Sign in first, then this line can go green.".into(),
                Value::Null,
            );
        };
        let model = match (&recommended, &carried) {
            (Some(recommended), Some(role)) if *recommended == backend => {
                role.get("model").cloned().unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        let project_id = input.project_id.as_deref();
        let candidates = || -> Outcome<Vec<Value>> {
            let agents = self.store.read(list_agents)?;
            kind_candidates(&agents, &input.role, project_id)
        };
        let runs = |agent: &Value| -> Outcome<bool> { Ok(bound(agent)? && dispatchable(agent)?) };

        let steps = match project_id {
            None => Vec::new(),
            Some(project) => self.store.read(|connection| {
                Ok(installed_steps_of_kind(
                    connection,
                    document,
                    project,
                    &input.role,
                ))
            })??,
        };
        let reachable = candidates()?;
        let reach = |id: &str| reachable.iter().find(|agent| agent["id"] == id);
        let mut named_ids: Vec<&str> = Vec::new();
        for step in &steps {
            if let Some(id) = step["agentId"].as_str()
                && !named_ids.contains(&id)
            {
                named_ids.push(id);
            }
        }
        for id in named_ids {
            if let Some(named) = reach(id)
                && !runs(named)?
            {
                self.bind_agent(agent_text(named, "id"), &backend, &model)?;
            }
        }
        let unnamed: Vec<&Value> = steps
            .iter()
            .filter(|step| {
                step["agentId"]
                    .as_str()
                    .is_none_or(|id| reach(id).is_none())
            })
            .collect();
        if !steps.is_empty() && unnamed.is_empty() {
            return staffed();
        }

        let pool = candidates()?;
        let mut agent: Option<Value> = None;
        for candidate in &pool {
            if runs(candidate)? {
                agent = Some(candidate.clone());
                break;
            }
        }
        if agent.is_none() {
            for candidate in &pool {
                if !runs(candidate)? {
                    agent = Some(candidate.clone());
                    break;
                }
            }
            if let Some(found) = &agent {
                self.bind_agent(agent_text(found, "id"), &backend, &model)?;
            }
        }

        let mut pipelines: Vec<&str> = Vec::new();
        for step in &unnamed {
            let id = agent_text(step, "pipelineId");
            if !pipelines.contains(&id) {
                pipelines.push(id);
            }
        }
        for pipeline_id in pipelines {
            let lock = crate::core::door::section_lock_for(
                &self.store,
                "pipeline:save",
                Some(&json!({ "pipelineId": pipeline_id })),
            )?;
            if !lock.is_null() {
                let line =
                    core_sections_rs::port::section_locked_line(lock.clone()).map_err(Thrown)?;
                return refused(line, lock);
            }
        }
        if !unnamed.is_empty()
            && let Some(project) = project_id
            && self.store.is_replica(None)
            && self.store.read(|connection| {
                crate::core::record::record_role::project_moved_to_the_record(connection, project)
            })?
        {
            return refused(
                "This project is held by your organisation's record, so which agent its steps run is chosen there.".into(),
                Value::Null,
            );
        }

        let agent_id = match agent {
            Some(agent) => agent_text(&agent, "id").to_owned(),
            None => {
                let lock = crate::core::door::section_lock_for(&self.store, "agents:save", None)?;
                if !lock.is_null() {
                    let line = core_sections_rs::port::section_locked_line(lock.clone())
                        .map_err(Thrown)?;
                    return refused(line, lock);
                }
                let allowed = carried
                    .as_ref()
                    .and_then(|role| role.get("allowedTools"))
                    .filter(|tools| !tools.is_null());
                let config = import::with_memory_note_grant(match allowed {
                    None => json!({}),
                    Some(tools) => json!({ "allowedTools": tools }),
                })?;
                let instructions = carried
                    .as_ref()
                    .and_then(|role| role["prompt"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let id = self.store.new_id();
                let now = self.store.now();
                self.store.write(|connection| {
                    import::create_agent(
                        connection,
                        &id,
                        &input.role,
                        &input.role,
                        &backend,
                        &model,
                        &instructions,
                        &config,
                        true,
                        now,
                    )
                })?;
                id
            }
        };
        for step in unnamed {
            let now = self.store.now();
            let step_id = agent_text(step, "id");
            self.store
                .write(|connection| set_step_agent(connection, step_id, &agent_id, now))?;
        }
        staffed()
    }

    /// `gallery:staffAssistant`.
    async fn staff_assistant(&self, backend: &str) -> Outcome<Option<Value>> {
        let refused = |problem: &str| Ok(Some(json!({ "ok": false, "problem": problem })));
        let signed_in = self.held.seams.signed_in().await?;
        if !signed_in.iter().any(|held| held == backend) {
            return refused(
                "Nothing on this machine is signed in to that, so the assistant would have nothing to run on. Sign in first, then this line can go green.",
            );
        }
        let Some(agent) = self
            .store
            .read(|connection| Ok(assistant_row(connection)))??
        else {
            return refused("This installation has no assistant to switch on.");
        };
        let id = agent_text(&agent, "id").to_owned();
        if agent_text(&agent, "provider") != backend {
            let now = self.store.now();
            let bound = self.store.write(|connection| {
                super::backends::set_agent_binding(connection, &id, backend, None, now)
            })?;
            let Some(bound) = bound else {
                return Ok(None);
            };
            if bound["bound"] != Value::Bool(true) {
                return Ok(Some(json!({ "ok": false, "problem": bound["problem"] })));
            }
        }
        if agent["enabled"] != Value::Bool(true) {
            let now = self.store.now();
            self.store.write(|connection| {
                connection.execute(
                    "UPDATE agents SET enabled = 1, updated_at = ?1, revision = revision + 1 \
                     WHERE id = ?2",
                    rusqlite::params![now, id],
                )?;
                Ok(())
            })?;
        }
        Ok(Some(json!({ "ok": true, "problem": null })))
    }

    /// `gallery:attachWorkspace` (`attachWorkspaceCommand`).
    async fn attach_workspace(&self, project_id: &str, path: &str, git: bool) -> Outcome<Value> {
        let refused = |problem: String| Ok(json!({ "ok": false, "problem": problem }));
        let attached = || Ok(json!({ "ok": true, "problem": null }));
        let Some(project) = self
            .store
            .read(|connection| get_project(connection, project_id))?
        else {
            return refused("That project no longer exists.".into());
        };
        let path = crate::ported::js_trim(path).to_owned();
        let kind = if git { GIT_WORKTREE_KIND } else { FOLDER_KIND };
        let problem = if git {
            crate::ported::workspaces::repository_path_problem(&path).await
        } else {
            crate::ported::workspaces::folder_path_problem(&path)
        };
        if let Some(problem) = problem {
            return refused(problem);
        }
        if git && let Some(refusal) = self.moving_refusal(project_id)? {
            return refused(refusal);
        }
        let _ = project;

        let listed = self
            .store
            .read(|connection| project_workspace_list(connection, project_id))?;
        if let Some(broken) = listed
            .iter()
            .find(|workspace| workspace["kind"] == kind && workspace_problem(workspace).is_some())
        {
            let mut config = broken["config"].as_object().cloned().unwrap_or_default();
            config.insert((if git { "repoPath" } else { "path" }).into(), json!(path));
            let parsed = crate::ported::workspaces::parse_config(
                &rusqlite::types::Value::Text(kind.into()),
                &Value::Object(config),
            )
            .ok_or_else(|| Thrown("a workspace config its kind's schema refuses".into()))?;
            let id = agent_text(broken, "id").to_owned();
            let now = self.store.now();
            self.store.write(|connection| {
                connection.execute(
                    "UPDATE workspaces SET config = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![js_stringify(&Value::Object(parsed)), now, id],
                )?;
                Ok(())
            })?;
            return attached();
        }

        if git {
            if self.repository_attached(&path)? {
                return refused(format!("{path} is already attached to EO as a repository."));
            }
            let config = crate::ported::workspaces::parse_config(
                &rusqlite::types::Value::Text(GIT_WORKTREE_KIND.into()),
                &json!({ "name": basename_or(&path), "repoPath": path }),
            )
            .ok_or_else(|| Thrown("a repository config the git schema refuses".into()))?;
            let id = self.store.new_id();
            let now = self.store.now();
            self.store.write(|connection| {
                connection.execute(
                    "INSERT INTO workspaces (id, project_id, kind, config, position, created_at, \
                     updated_at) VALUES (?1, NULL, ?2, ?3, 0, ?4, ?4)",
                    rusqlite::params![
                        id,
                        GIT_WORKTREE_KIND,
                        js_stringify(&Value::Object(config)),
                        now
                    ],
                )?;
                Ok(())
            })?;
            let now = self.store.now();
            self.store.write(|connection| {
                crate::ported::workspaces::add_workspace_to_project(
                    connection, now, project_id, &id,
                )
                .map_err(fault)
            })?;
            return attached();
        }

        using::create_folder_workspace(&self.store, project_id, &path)?;
        attached()
    }
}

/// `setStepAgent(db, id, agentId)`: the step's agent, and its pipeline's `updated_at`.
pub(super) fn set_step_agent(
    connection: &Connection,
    step_id: &str,
    agent_id: &str,
    now: i64,
) -> rusqlite::Result<()> {
    let pipeline: Option<String> = connection
        .query_row(
            "UPDATE pipeline_steps SET agent_id = ?1 WHERE id = ?2 RETURNING pipeline_id",
            rusqlite::params![agent_id, step_id],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    if let Some(pipeline) = pipeline {
        connection.execute(
            "UPDATE pipelines SET updated_at = ?1 WHERE id = ?2",
            rusqlite::params![now, pipeline],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_basename_is_nodes() {
        assert_eq!(basename_or("/home/me/repo"), "repo");
        assert_eq!(basename_or("/home/me/repo/"), "repo");
        assert_eq!(basename_or("/"), "/");
    }

    #[test]
    fn a_missing_template_says_which_case() {
        let named = |token: Option<&str>| Named {
            slug: "weekly".into(),
            token: token.map(str::to_owned),
        };
        assert_eq!(
            missing(&named(None)),
            "EO has no template called \"weekly\"."
        );
        assert_eq!(
            missing(&named(Some(""))),
            "EO has no template called \"weekly\"."
        );
        assert!(missing(&named(Some("abc"))).starts_with("\"weekly\" has been published again"));
    }

    #[test]
    fn a_record_payload_is_strings() {
        let fields = json!({ "answers": { "a": 1 } });
        let mut issues = Vec::new();
        let fields = fields.as_object().expect("an object");
        assert!(record(fields, "answers", &mut issues).is_none());
        assert_eq!(
            issues,
            vec!["Invalid input: expected string, received number".to_owned()]
        );
    }
}
