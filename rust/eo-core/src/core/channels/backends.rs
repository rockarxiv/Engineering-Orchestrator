//! W8 C4b (rust/W8.md): the agents', backends' and tools' channels that ask something of this
//! machine as well as of the database, answered on the router once the core owns `core` (and
//! `runtimes`, which it drives):
//!
//! - `agents:setBinding` — `setAgentBindingChecked` (`ipc/sandboxCommands.ts`, EO-935): a
//!   sandboxed agent moved onto another backend has that backend's sandbox asked of the binary
//!   the agent would run, and is not moved where it cannot start; then `setAgentBinding`
//!   (`ipc/configCommands.ts`): an agent that is not here or archived refused, the organisation's
//!   backends (`readPolicy`, `backendAllowed`, `bindingRefusal`), and the row's backend and model.
//!   `config:changed` when it was bound.
//! - `agents:save` — `saveAgentChecked`: a save that turns the sandbox on for a binary it was not
//!   on for asks it first (`sandboxSaveRefusal`), then `saveAgent`: a deleted agent, the
//!   organisation's backends, a system agent's scope, a project that is not there, the prompt's
//!   provenance (`loadRolePrompt`, `promptHash`), `config` replaced only when sent, the
//!   `memory_note` grant a new agent is given (`withMemoryNoteGrant`), and the warning a disabled
//!   agent that steps name costs. `config:changed` whatever it answered.
//! - `providers:sandbox` — `sandboxStatus`: the sandbox asked of the binary dispatch would run.
//! - `providers:capabilities` — `capabilitiesFor`, and with `refreshModels` the live list: the
//!   runtime's status (disabled says so), Codex's `model/list` through the provider host.
//! - `planUsage:get` — the supervisor's plan usage store (`planUsage.view()`), which the core's
//!   own reads fill ([`crate::core::supervisor::plan_usage_reads`]).
//! - `sideCalls:smallModels` — `describeSmallModels`: each backend's chosen small model, and its
//!   default as the provider host prices it.
//! - `cliTools:detect` and `cliTools:draft` — `detectCliTool` and `draftCliToolDescription`
//!   (`agentAttachments/cliTools.ts`), on [`crate::core::providers::cli_tools`].
//!
//! What only this machine answers is a [`Machine`]: [`OnTheCore`] asks the core's runtimes (the
//! sandbox probe, `dispatchedRuntimePath`, a runtime's status) and supervisor (its provider host,
//! its plan usage store); the replay's answers what the recording kept. Handed back to the
//! backend whole ([`Writer::forward`]): a binding or save whose organisation policy publishes an
//! MCP server whose URL's host is not ASCII (its reading turns on UTS 46, which only the backend's
//! `URL` judges; as `agents:customise` hands it back, rust/W8.md LE-1), and a live model list or
//! a small model's default before the provider host is up. Claude's live model list is the Agent
//! SDK's `supportedModels`, which the provider host reads (`claudeModels`, LE-1).
//!
//! No agent widens its own tool surface here (invariant 11): these are a person's channels, the
//! window's door, and the one grant written is the `memory_note` grant every new agent is given.
//!
//! Parity: `apps/desktop/src/main/shell/ported.backends.test.ts` records
//! `apps/shell/tests/fixtures/ported-backends.json` through the real handlers with a stand-in
//! sandbox; `apps/shell/tests/ported/backends.rs` replays it.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::{Map, Value, json};

use crate::core::actor::CoreHandle;
use crate::core::owns::RustOwns;
use crate::ported::agents_writes::{
    Backends, POLICY_KEY, as_the_person, binding_refusal, boolean, copy_view, failure,
    js_stringify, js_text, parsed, policy_backends, prompt_hash, steps_in_words, string,
    with_memory_note_grant,
};
use crate::ported::write::Writer;
use crate::ported::{expected, js, js_trim, object, ok, refused};
use crate::router::{Answer, Request, Router};

/// The channels answered here.
pub const CHANNELS: [&str; 8] = [
    "agents:setBinding",
    "agents:save",
    "providers:sandbox",
    "providers:capabilities",
    "planUsage:get",
    "sideCalls:smallModels",
    "cliTools:detect",
    "cliTools:draft",
];

/// A question this machine answers, asked from a router handler.
pub type Asked<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// What only this machine knows: its sandbox, its runtimes, its provider host and the plan usage
/// it has read.
pub trait Machine: Send + Sync {
    /// `check(provider, dispatchedRuntimePath(context, { provider, executablePath }))`: whether
    /// this backend's sandbox can start, asked of the binary a dispatch would run for this
    /// configured path; `None` for a backend with no sandbox of its own.
    fn sandbox(&self, provider: &str, executable_path: Option<&str>) -> Asked<Option<Value>>;
    /// The live model list for `providers:capabilities`: `{disabled: label}` for a runtime
    /// disabled in Runtimes, `fetchCodexModels`' or `fetchClaudeModels`' answer (`{ok, models}`
    /// or `{ok: false, reason}`), or `None` where this cannot ask (the backend answers).
    fn live_models(&self, provider: &str) -> Asked<Option<Value>>;
    /// `defaultSmallModel(backend, sources)`: `{model, note}`, or `None` where the provider host
    /// cannot be asked yet (the backend answers).
    fn small_model_default(&self, backend: &str) -> Asked<Option<Value>>;
    /// `planUsage.view()`.
    fn plan_usage(&self) -> Asked<Value>;
}

/// The channels, on the router, where the core owns `core` and `runtimes`.
pub fn register(
    router: Router,
    owns: &RustOwns,
    core: &CoreHandle,
    writer: Arc<Writer>,
    prompts: PathBuf,
) -> Router {
    if !owns.has(super::OWNER) || !owns.has(crate::core::runtimes::NAME) {
        return router;
    }
    register_with(router, writer, prompts, Arc::new(OnTheCore(core.clone())))
}

/// The channels, answering what only the machine knows with `machine`.
pub fn register_with(
    router: Router,
    writer: Arc<Writer>,
    prompts: PathBuf,
    machine: Arc<dyn Machine>,
) -> Router {
    let prompts = Arc::new(prompts);
    let (bind_writer, bind_machine) = (Arc::clone(&writer), Arc::clone(&machine));
    let (save_writer, save_machine) = (Arc::clone(&writer), Arc::clone(&machine));
    let sandbox_machine = Arc::clone(&machine);
    let (capabilities_writer, capabilities_machine) = (Arc::clone(&writer), Arc::clone(&machine));
    let usage_machine = Arc::clone(&machine);
    let (small_writer, small_machine) = (Arc::clone(&writer), machine);
    router
        .with("agents:setBinding", move |request: Request| -> Answer {
            set_binding(Arc::clone(&bind_writer), Arc::clone(&bind_machine), request)
        })
        .with("agents:save", move |request: Request| -> Answer {
            save(
                Arc::clone(&save_writer),
                Arc::clone(&save_machine),
                Arc::clone(&prompts),
                request,
            )
        })
        .with("providers:sandbox", move |request: Request| -> Answer {
            let machine = Arc::clone(&sandbox_machine);
            Box::pin(async move {
                let channel = request.channel.clone();
                let (provider, executable_path) = match sandbox_payload(request.payload.as_ref())
                {
                    Ok(payload) => payload,
                    Err(issues) => return refused(&channel, issues),
                };
                match machine
                    .sandbox(&provider, executable_path.as_deref())
                    .await
                {
                    Ok(answer) => ok(json!({ "sandbox": answer })),
                    Err(error) => internal(&channel, &error),
                }
            })
        })
        .with("providers:capabilities", move |request: Request| -> Answer {
            capabilities(
                Arc::clone(&capabilities_writer),
                Arc::clone(&capabilities_machine),
                request,
            )
        })
        .with("planUsage:get", move |request: Request| -> Answer {
            let machine = Arc::clone(&usage_machine);
            Box::pin(async move {
                if let Err(issues) = crate::ported::check_void(request.payload.as_ref()) {
                    return refused(&request.channel, issues);
                }
                match machine.plan_usage().await {
                    Ok(view) => ok(view),
                    Err(error) => internal(&request.channel, &error),
                }
            })
        })
        .with("sideCalls:smallModels", move |request: Request| -> Answer {
            small_models(Arc::clone(&small_writer), Arc::clone(&small_machine), request)
        })
        .with("cliTools:detect", move |request: Request| -> Answer {
            Box::pin(async move {
                match command_payload(request.payload.as_ref()) {
                    Err(issues) => refused(&request.channel, issues),
                    Ok(command) => {
                        let options = crate::core::providers::cli_tools::ProbeOptions::default();
                        ok(json!({
                            "detection": crate::core::providers::cli_tools::detect_cli_tool(&command, &options),
                        }))
                    }
                }
            })
        })
        .with("cliTools:draft", move |request: Request| -> Answer {
            Box::pin(async move {
                match command_payload(request.payload.as_ref()) {
                    Err(issues) => refused(&request.channel, issues),
                    Ok(command) => {
                        let options = crate::core::providers::cli_tools::ProbeOptions::default();
                        ok(json!({
                            "draft": crate::core::providers::cli_tools::draft_cli_tool_description(&command, &options).await,
                        }))
                    }
                }
            })
        })
}

/// `handleIpcRequest`'s answer for a handler that threw, in the packaged build's words.
fn internal(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// `{ ok: false, error }` for a response that fails its own schema.
fn fails_its_schema(channel: &str) -> Value {
    json!({
        "ok": false,
        "error": {
            "message": format!(
                "Error: Handler for \"{channel}\" returned a response that fails its own schema"
            ),
        },
    })
}

// ── The payloads, as the contract's zod schemas read them ────────────

const TOO_SMALL: &str = "Too small: expected string to have >=1 characters";

/// `z.string().min(1)`.
fn non_empty(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    let text = string(fields, key, issues)?;
    if text.is_empty() {
        issues.push(TOO_SMALL.into());
        return None;
    }
    Some(text)
}

/// `z.string().nullable().default(null)`.
fn model(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Option<String>> {
    match fields.get("model") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `agents:setBinding`'s `{ agentId, provider, model }`.
struct Binding {
    agent_id: String,
    provider: String,
    model: Option<String>,
}

fn binding_payload(payload: Option<&Value>) -> Result<Binding, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let agent_id = string(fields, "agentId", &mut issues);
    let provider = non_empty(fields, "provider", &mut issues);
    let model = model(fields, &mut issues);
    match (agent_id, provider, model) {
        (Some(agent_id), Some(provider), Some(model)) if issues.is_empty() => Ok(Binding {
            agent_id,
            provider,
            model,
        }),
        _ => Err(issues),
    }
}

/// `agents:save`'s payload.
struct Draft {
    id: Option<String>,
    name: String,
    role: String,
    provider: String,
    model: Option<String>,
    instructions: String,
    enabled: bool,
    /// `AgentConfigSchema.optional()`: absent leaves what is stored (EO-185).
    config: Option<Map<String, Value>>,
    /// `z.string().nullable().optional()`: absent is `None`, null is `Some(None)`.
    project_id: Option<Option<String>>,
}

fn save_payload(payload: Option<&Value>) -> Result<Draft, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = match fields.get("id") {
        None => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let name = non_empty(fields, "name", &mut issues);
    let role = string(fields, "role", &mut issues).and_then(|role| {
        let slug = !role.is_empty()
            && role
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if slug {
            Some(role)
        } else {
            issues.push("Use lowercase letters, digits and underscores.".into());
            None
        }
    });
    let provider = non_empty(fields, "provider", &mut issues);
    let model = model(fields, &mut issues);
    let instructions = string(fields, "instructions", &mut issues);
    let enabled = match fields.get("enabled") {
        None => Some(true),
        Some(_) => boolean(fields, "enabled", &mut issues),
    };
    let config = match fields.get("config") {
        None => Some(None),
        Some(Value::Object(config)) => {
            // `sandboxed: z.boolean().nullable().optional()`, then the catchall's keys as sent.
            match config.get("sandboxed") {
                None | Some(Value::Null | Value::Bool(_)) => {
                    let mut parsed = Map::new();
                    if let Some(sandboxed) = config.get("sandboxed") {
                        parsed.insert("sandboxed".into(), sandboxed.clone());
                    }
                    for (key, value) in config {
                        if key != "sandboxed" {
                            parsed.insert(key.clone(), value.clone());
                        }
                    }
                    Some(Some(parsed))
                }
                other => {
                    issues.push(expected("boolean", other));
                    None
                }
            }
        }
        other => {
            issues.push(expected("object", other));
            None
        }
    };
    let project_id = match fields.get("projectId") {
        None => Some(None),
        Some(Value::Null) => Some(Some(None)),
        Some(Value::String(id)) => Some(Some(Some(id.clone()))),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match (
        id,
        name,
        role,
        provider,
        model,
        instructions,
        enabled,
        config,
        project_id,
    ) {
        (
            Some(id),
            Some(name),
            Some(role),
            Some(provider),
            Some(model),
            Some(instructions),
            Some(enabled),
            Some(config),
            Some(project_id),
        ) if issues.is_empty() => Ok(Draft {
            id,
            name,
            role,
            provider,
            model,
            instructions,
            enabled,
            config,
            project_id,
        }),
        _ => Err(issues),
    }
}

/// `providers:sandbox`'s `{ provider, executablePath? }`.
fn sandbox_payload(payload: Option<&Value>) -> Result<(String, Option<String>), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let provider = string(fields, "provider", &mut issues);
    let path = match fields.get("executablePath") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(path)) => Some(Some(path.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match (provider, path) {
        (Some(provider), Some(path)) if issues.is_empty() => Ok((provider, path)),
        _ => Err(issues),
    }
}

/// `providers:capabilities`' `{ provider, refreshModels }`.
fn capabilities_payload(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let provider = string(fields, "provider", &mut issues);
    let refresh = match fields.get("refreshModels") {
        None => Some(false),
        Some(_) => boolean(fields, "refreshModels", &mut issues),
    };
    match (provider, refresh) {
        (Some(provider), Some(refresh)) if issues.is_empty() => Ok((provider, refresh)),
        _ => Err(issues),
    }
}

/// `cliTools:detect` and `cliTools:draft`'s `{ command }`.
fn command_payload(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    string(fields, "command", &mut issues).ok_or(issues)
}

// ── The agent as `getAgent` reads it ─────────────────────────────────

/// The columns of an agent row these handlers read.
struct Agent {
    name: String,
    provider: String,
    role: String,
    config: Value,
    enabled: bool,
    archived: bool,
    deleted: bool,
    project_id: Option<String>,
}

fn agent(transaction: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Agent>> {
    let row = transaction
        .query_row(
            "SELECT name, provider, role, config, enabled, archived_at, deleted_at, project_id \
             FROM agents WHERE id = ?1",
            [id],
            |row| {
                (0..8)
                    .map(|index| row.get::<_, Sql>(index))
                    .collect::<rusqlite::Result<Vec<Sql>>>()
            },
        )
        .optional()?;
    let Some(row) = row else {
        return Ok(None);
    };
    let text = |value: &Sql| match value {
        Sql::Text(text) => text.clone(),
        _ => String::new(),
    };
    Ok(Some(Agent {
        name: text(&row[0]),
        provider: text(&row[1]),
        role: text(&row[2]),
        config: parsed(&row[3], "agents.config")?,
        enabled: js::drizzle_bool(rusqlite::types::ValueRef::from(&row[4])),
        archived: !matches!(row[5], Sql::Null),
        deleted: !matches!(row[6], Sql::Null),
        project_id: match &row[7] {
            Sql::Text(id) => Some(id.clone()),
            _ => None,
        },
    }))
}

/// `agentSandboxed({ config })`.
fn sandboxed(config: &Value) -> bool {
    config.get("sandboxed") == Some(&Value::Bool(true))
}

/// `executablePathIn(config)`: a string that is not blank.
fn executable_path_in(config: &Value) -> Option<String> {
    config
        .get("executablePath")
        .and_then(Value::as_str)
        .filter(|path| !js_trim(path).is_empty())
        .map(str::to_owned)
}

/// What `readPolicy(db)` says of a provider this write would put an agent on: allowed, refused
/// with the sentence, or not known here.
enum Allowed {
    Yes,
    Refused(String),
    Unknown,
}

fn backend_allowed(
    transaction: &rusqlite::Connection,
    provider: &str,
) -> rusqlite::Result<Allowed> {
    Ok(
        match policy_backends(crate::ported::store::setting_in(transaction, POLICY_KEY)?) {
            Backends::Any => Allowed::Yes,
            _ if provider.is_empty() => Allowed::Yes,
            Backends::Only(names) if names.iter().any(|name| name == provider) => Allowed::Yes,
            Backends::Only(names) => Allowed::Refused(binding_refusal(provider, &names)),
            Backends::Unknown => Allowed::Unknown,
        },
    )
}

/// The sandbox's answer, when it says this machine cannot start it: `(reason, fix)`.
fn unavailable(answer: Option<&Value>) -> Option<(String, String)> {
    let answer = answer?;
    if answer.get("available") != Some(&Value::Bool(false)) {
        return None;
    }
    Some((js_text(&answer["reason"]), js_text(&answer["fix"])))
}

// ── `agents:setBinding` ──────────────────────────────────────────────

/// What `setAgentBinding`'s write did.
enum Bound {
    Answer(Value),
    Back,
}

fn set_binding(writer: Arc<Writer>, machine: Arc<dyn Machine>, request: Request) -> Answer {
    Box::pin(async move {
        let channel = request.channel.clone();
        let payload = as_the_person(request.payload.as_ref());
        let binding = match binding_payload(payload.as_ref()) {
            Ok(binding) => binding,
            Err(issues) => return refused(&channel, issues),
        };
        // `setAgentBindingChecked`: a sandboxed agent's new backend's sandbox, asked first.
        let found = match writer.read(|connection| agent(connection, &binding.agent_id)) {
            Ok(found) => found,
            Err(error) => return internal(&channel, &error),
        };
        if let Some(found) = found
            && sandboxed(&found.config)
            && found.provider != binding.provider
        {
            let path = executable_path_in(&found.config);
            let answer = match machine.sandbox(&binding.provider, path.as_deref()).await {
                Ok(answer) => answer,
                Err(error) => return internal(&channel, &error),
            };
            if let Some((reason, fix)) = unavailable(answer.as_ref()) {
                return ok(json!({
                    "bound": false,
                    "problem": format!(
                        "{} runs sandboxed, and this machine cannot start the \"{}\" sandbox, so EO did not move it there: {reason} {fix} Nothing was changed.",
                        found.name, binding.provider
                    ),
                }));
            }
        }
        let now = writer.now();
        let written = writer.write(|transaction| bind(transaction, &binding, now));
        match written {
            Err(error) => internal(&channel, &error),
            Ok(Bound::Back) => writer.forward(request).await,
            Ok(Bound::Answer(answer)) => {
                if answer["bound"] == Value::Bool(true) {
                    writer.push("config:changed", json!({}));
                }
                ok(answer)
            }
        }
    })
}

/// `setAgentBinding(db, { agentId, provider, model })` from another door (W8 C6's
/// `gallery:staffAssistant`): `{ bound, problem }`, or `None` where the organisation's policy is
/// one this cannot read and the backend must answer.
pub(crate) fn set_agent_binding(
    transaction: &rusqlite::Connection,
    agent_id: &str,
    provider: &str,
    model: Option<&str>,
    now: i64,
) -> rusqlite::Result<Option<Value>> {
    let binding = Binding {
        agent_id: agent_id.to_owned(),
        provider: provider.to_owned(),
        model: model.map(str::to_owned),
    };
    Ok(match bind(transaction, &binding, now)? {
        Bound::Answer(answer) => Some(answer),
        Bound::Back => None,
    })
}

/// `setAgentBinding`.
fn bind(
    transaction: &rusqlite::Connection,
    binding: &Binding,
    now: i64,
) -> rusqlite::Result<Bound> {
    let Some(found) = agent(transaction, &binding.agent_id)? else {
        return Ok(Bound::Answer(
            json!({ "bound": false, "problem": "EO has no agent with that id on this machine." }),
        ));
    };
    if found.archived {
        return Ok(Bound::Answer(json!({
            "bound": false,
            "problem": "That agent is archived. It is dispatched to nothing, so there is no backend for it to run on.",
        })));
    }
    if found.provider != binding.provider {
        match backend_allowed(transaction, &binding.provider)? {
            Allowed::Yes => {}
            Allowed::Refused(problem) => {
                return Ok(Bound::Answer(json!({ "bound": false, "problem": problem })));
            }
            Allowed::Unknown => return Ok(Bound::Back),
        }
    }
    transaction.execute(
        "UPDATE agents SET provider = ?1, model = ?2, updated_at = ?3, revision = revision + 1 \
         WHERE id = ?4",
        rusqlite::params![binding.provider, binding.model, now, binding.agent_id],
    )?;
    Ok(Bound::Answer(json!({ "bound": true, "problem": null })))
}

// ── `agents:save` ────────────────────────────────────────────────────

/// What `saveAgent`'s write did.
enum Saved {
    /// `{ saved: false, agent: null, problem }`.
    Refused(String),
    /// The answer, or `None` where the response schema refuses the saved agent.
    Done(Option<Value>),
    Back,
}

fn save(
    writer: Arc<Writer>,
    machine: Arc<dyn Machine>,
    prompts: Arc<PathBuf>,
    request: Request,
) -> Answer {
    Box::pin(async move {
        let channel = request.channel.clone();
        let payload = as_the_person(request.payload.as_ref());
        let draft = match save_payload(payload.as_ref()) {
            Ok(draft) => draft,
            Err(issues) => return refused(&channel, issues),
        };
        let answered = |answer: Value| {
            // The handler announces whatever `saveAgentChecked` answered.
            writer.push("config:changed", json!({}));
            ok(answer)
        };
        // `sandboxSaveRefusal`.
        let existing = match &draft.id {
            None => None,
            Some(id) => match writer.read(|connection| agent(connection, id)) {
                Ok(existing) => existing,
                Err(error) => return internal(&channel, &error),
            },
        };
        let config = match (&draft.config, &existing) {
            (Some(config), _) => Value::Object(config.clone()),
            (None, Some(existing)) => existing.config.clone(),
            (None, None) => json!({}),
        };
        if sandboxed(&config) {
            let executable = executable_path_in(&config);
            let already = existing.as_ref().is_some_and(|existing| {
                sandboxed(&existing.config)
                    && existing.provider == draft.provider
                    && executable_path_in(&existing.config) == executable
            });
            if !already {
                let answer = match machine
                    .sandbox(&draft.provider, executable.as_deref())
                    .await
                {
                    Ok(answer) => answer,
                    Err(error) => return internal(&channel, &error),
                };
                if let Some((reason, fix)) = unavailable(answer.as_ref()) {
                    return answered(json!({
                        "saved": false,
                        "agent": null,
                        "problem": format!(
                            "This machine cannot start the \"{}\" sandbox, so EO did not turn the sandbox on for {}: {reason} {fix} Nothing was saved. Save without `sandboxed` to keep the agent unsandboxed.",
                            draft.provider, draft.name
                        ),
                    }));
                }
            }
        }
        let (now, minted) = (writer.now(), writer.new_id());
        match writer.write(|transaction| save_agent(transaction, &draft, &prompts, now, minted)) {
            Err(error) => internal(&channel, &error),
            Ok(Saved::Back) => writer.forward(request).await,
            Ok(Saved::Refused(problem)) => {
                answered(json!({ "saved": false, "agent": null, "problem": problem }))
            }
            Ok(Saved::Done(None)) => fails_its_schema(&channel),
            Ok(Saved::Done(Some(answer))) => answered(answer),
        }
    })
}

/// `saveAgent`, in one transaction.
fn save_agent(
    transaction: &Transaction<'_>,
    draft: &Draft,
    prompts: &std::path::Path,
    now: i64,
    minted: String,
) -> rusqlite::Result<Saved> {
    let existing = match &draft.id {
        Some(id) => agent(transaction, id)?,
        None => None,
    };
    if existing.as_ref().is_some_and(|existing| existing.deleted) {
        return Ok(Saved::Refused("That agent has been deleted.".into()));
    }
    let was_on = existing.as_ref().map(|existing| existing.provider.as_str());
    if was_on != Some(draft.provider.as_str()) {
        match backend_allowed(transaction, &draft.provider)? {
            Allowed::Yes => {}
            Allowed::Refused(problem) => return Ok(Saved::Refused(problem)),
            Allowed::Unknown => return Ok(Saved::Back),
        }
    }
    let project_id = match &draft.project_id {
        Some(project_id) => project_id.clone(),
        None => existing
            .as_ref()
            .and_then(|existing| existing.project_id.clone()),
    };
    let role = existing
        .as_ref()
        .map_or(draft.role.as_str(), |existing| existing.role.as_str());
    if role == "system" && project_id.is_some() {
        return Ok(Saved::Refused(
            "A system agent cannot belong to a project: the assistant is one agent with the same instructions for everyone, \
             so it is always global. Leave the project out, or give the project an agent in another role."
                .into(),
        ));
    }
    if let Some(project) = &project_id {
        let found = transaction
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1 LIMIT 1",
                [project],
                |_| Ok(()),
            )
            .optional()?;
        if found.is_none() {
            return Ok(Saved::Refused(
                "EO has no project with that id, so there is nothing to scope this agent to."
                    .into(),
            ));
        }
    }
    // Who wrote the text (0033): EO, only where it is verbatim the prompt this build ships.
    let shipped =
        crate::ported::registry::load_role_prompt(prompts, &draft.role).map_err(failure)?;
    let provenance = shipped
        .filter(|shipped| js_trim(&draft.instructions) == shipped)
        .map(|shipped| prompt_hash(&shipped));
    let id = match &draft.id {
        Some(id) => {
            let mut columns = vec![
                ("name", Sql::Text(draft.name.clone())),
                ("provider", Sql::Text(draft.provider.clone())),
                ("model", draft.model.clone().map_or(Sql::Null, Sql::Text)),
                ("instructions", Sql::Text(draft.instructions.clone())),
                ("prompt_hash", provenance.map_or(Sql::Null, Sql::Text)),
                ("enabled", Sql::Integer(i64::from(draft.enabled))),
            ];
            if let Some(config) = &draft.config {
                columns.push((
                    "config",
                    Sql::Text(js_stringify(&Value::Object(config.clone()))),
                ));
            }
            columns.push((
                "project_id",
                project_id.clone().map_or(Sql::Null, Sql::Text),
            ));
            columns.push(("updated_at", Sql::Integer(now)));
            let set: Vec<String> = columns
                .iter()
                .enumerate()
                .map(|(index, (column, _))| format!("{column} = ?{}", index + 1))
                .collect();
            let mut values: Vec<Sql> = columns.into_iter().map(|(_, value)| value).collect();
            values.push(Sql::Text(id.clone()));
            let updated = transaction.execute(
                &format!(
                    "UPDATE agents SET {}, revision = revision + 1 WHERE id = ?{}",
                    set.join(", "),
                    values.len()
                ),
                rusqlite::params_from_iter(values),
            )?;
            if updated == 0 {
                // `updateAgent` returns nothing for an id no row has, and `saveAgent` throws.
                return Err(failure(format!("no agent {id} to update")));
            }
            id.clone()
        }
        None => {
            let config = with_memory_note_grant(draft.config.clone().unwrap_or_default());
            let id = minted;
            transaction.execute(
                "INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, \
                 enabled, project_id, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                rusqlite::params![
                    id,
                    draft.name,
                    draft.role,
                    draft.provider,
                    draft.model,
                    draft.instructions,
                    provenance,
                    js_stringify(&Value::Object(config)),
                    draft.enabled,
                    project_id,
                    now,
                ],
            )?;
            id
        }
    };
    let Some(mut view) = copy_view(transaction, &id, prompts)? else {
        return Ok(Saved::Done(None));
    };
    // Disabling is allowed (EO-876), and this is what it costs.
    let steps = view["steps"].as_array().cloned().unwrap_or_default();
    let stopped = existing.as_ref().is_some_and(|existing| existing.enabled)
        && view["enabled"] == Value::Bool(false)
        && !steps.is_empty();
    let warning = if stopped {
        json!(format!(
            "{} is disabled, so nothing runs on {} until it is enabled again or {} another agent.",
            js_text(&view["name"]),
            steps_in_words(&steps),
            if steps.len() == 1 {
                "that step names"
            } else {
                "those steps name"
            }
        ))
    } else {
        Value::Null
    };
    let agent = view.take();
    Ok(Saved::Done(Some(json!({
        "saved": true,
        "agent": agent,
        "problem": null,
        "warning": warning,
    }))))
}

// ── `providers:capabilities` ─────────────────────────────────────────

/// `capabilitiesFor(provider)`: what EO knows of a backend before asking it anything.
pub(crate) fn capabilities_for(provider: &str) -> Value {
    let (live, efforts, sandboxes): (bool, &[&str], bool) = match provider {
        "claude" => (true, &["low", "medium", "high", "xhigh", "max"], true),
        "codex" => (true, &["minimal", "low", "medium", "high", "xhigh"], true),
        _ => (false, &[], false),
    };
    json!({
        "provider": provider,
        "models": [],
        "modelsAreLive": live,
        "reasoningEfforts": efforts,
        "sandboxes": sandboxes,
    })
}

fn capabilities(writer: Arc<Writer>, machine: Arc<dyn Machine>, request: Request) -> Answer {
    Box::pin(async move {
        let channel = request.channel.clone();
        let (provider, refresh) = match capabilities_payload(request.payload.as_ref()) {
            Ok(payload) => payload,
            Err(issues) => return refused(&channel, issues),
        };
        let capabilities = capabilities_for(&provider);
        if !refresh || capabilities["modelsAreLive"] != Value::Bool(true) {
            return ok(json!({ "capabilities": capabilities, "models": [], "problem": null }));
        }
        let fetched = match machine.live_models(&provider).await {
            Ok(Some(fetched)) => fetched,
            Ok(None) => return writer.forward(request).await,
            Err(error) => {
                return ok(json!({ "capabilities": capabilities, "models": [], "problem": error }));
            }
        };
        if let Some(label) = fetched.get("disabled") {
            return ok(json!({
                "capabilities": capabilities,
                "models": [],
                "problem": format!("{} is disabled in Runtimes.", js_text(label)),
            }));
        }
        if fetched["ok"] == Value::Bool(true) {
            let models = fetched["models"].clone();
            let mut capabilities = capabilities;
            capabilities["models"] = models.clone();
            ok(json!({ "capabilities": capabilities, "models": models, "problem": null }))
        } else {
            ok(json!({
                "capabilities": capabilities,
                "models": [],
                "problem": js_text(&fetched["reason"]),
            }))
        }
    })
}

// ── `sideCalls:smallModels` ──────────────────────────────────────────

/// `SMALL_MODEL_BACKENDS`.
const SMALL_MODEL_BACKENDS: [&str; 2] = ["claude", "codex"];

fn small_models(writer: Arc<Writer>, machine: Arc<dyn Machine>, request: Request) -> Answer {
    Box::pin(async move {
        let channel = request.channel.clone();
        if let Err(issues) = crate::ported::check_void(request.payload.as_ref()) {
            return refused(&channel, issues);
        }
        let mut backends = Vec::new();
        for backend in SMALL_MODEL_BACKENDS {
            // `chosenSmallModel(db, backend)`: a string that is not blank, trimmed.
            let key = format!("sideCalls.smallModel.{backend}");
            let chosen = match writer
                .read(|connection| crate::ported::store::setting_in(connection, &key))
            {
                Ok(stored) => stored
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(|chosen| js_trim(chosen).to_owned())
                    .filter(|chosen| !chosen.is_empty()),
                Err(error) => return internal(&channel, &error),
            };
            let fallback = match machine.small_model_default(backend).await {
                Ok(Some(fallback)) => fallback,
                Ok(None) => return writer.forward(request).await,
                Err(error) => return internal(&channel, &error),
            };
            backends.push(json!({
                "backend": backend,
                "chosen": chosen,
                "defaultModel": fallback.get("model").cloned().unwrap_or(Value::Null),
                "defaultNote": fallback.get("note").cloned().unwrap_or_else(|| json!("")),
            }));
        }
        ok(json!({ "backends": backends }))
    })
}

// ── On the core ──────────────────────────────────────────────────────

/// [`Machine`] answered by the core's runtimes and supervisor.
pub struct OnTheCore(pub CoreHandle);

impl OnTheCore {
    fn ask(&self, method: &str, args: Value) -> Asked<Value> {
        self.0.call(method, args)
    }

    /// `runtimeStatus(runtimes, { provider }).runtime`, without asking the binary.
    fn runtime(&self, provider: &str) -> Asked<Value> {
        let asked = self.ask(
            "core.runtimes.statusWithoutAuth",
            json!({ "provider": provider }),
        );
        Box::pin(async move { Ok(asked.await?["runtime"].clone()) })
    }
}

impl Machine for OnTheCore {
    fn sandbox(&self, provider: &str, executable_path: Option<&str>) -> Asked<Option<Value>> {
        let asked = self.ask(
            "core.runtimes.sandbox",
            json!({ "provider": provider, "executablePath": executable_path }),
        );
        Box::pin(async move {
            let answer = asked.await?;
            Ok((!answer.is_null()).then_some(answer))
        })
    }

    fn live_models(&self, provider: &str) -> Asked<Option<Value>> {
        let runtime = self.runtime(provider);
        let codex = provider == "codex";
        let core = self.0.clone();
        Box::pin(async move {
            let runtime = runtime.await?;
            if runtime["enabled"] == Value::Bool(false) {
                return Ok(Some(json!({ "disabled": runtime["label"] })));
            }
            let path = runtime.get("path").cloned().unwrap_or(Value::Null);
            if codex && path.is_null() {
                return Ok(Some(json!({
                    "ok": false,
                    "reason": "The Codex CLI is not installed. You can still type a model name.",
                })));
            }
            // Claude's list is the Agent SDK's `supportedModels`: the `initialize` answer's
            // models, which the provider host reads (`claudeModels`, rust/W8.md LE-1).
            let question = if codex { "codexModels" } else { "claudeModels" };
            match core
                .call(
                    "core.supervisor.askProviderHost",
                    json!({ "t": question, "args": { "executablePath": path } }),
                )
                .await
            {
                Ok(answer) => Ok(Some(answer)),
                // The provider host is not up yet: the backend asks the CLI itself.
                Err(_) => Ok(None),
            }
        })
    }

    fn small_model_default(&self, backend: &str) -> Asked<Option<Value>> {
        let runtime = self.runtime("codex");
        let core = self.0.clone();
        let backend = backend.to_owned();
        Box::pin(async move {
            let path = runtime.await?.get("path").cloned().unwrap_or(Value::Null);
            match core
                .call(
                    "core.supervisor.askProviderHost",
                    json!({
                        "t": "smallModelDefault",
                        "args": { "backend": backend, "executablePath": path },
                    }),
                )
                .await
            {
                Ok(answer) => Ok(Some(answer)),
                Err(_) => Ok(None),
            }
        })
    }

    fn plan_usage(&self) -> Asked<Value> {
        self.ask("core.supervisor.planUsage", json!({}))
    }
}
