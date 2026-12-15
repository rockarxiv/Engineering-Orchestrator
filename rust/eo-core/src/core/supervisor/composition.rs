//! The engine's composition, answered by the core (rust/W8.md R2): what the supervisor asks as
//! `call pack.engine.<method>` and `call pack.context.buildTurnContext` (`shell/coreLoop.ts`'s
//! `packAnswers`), answered here from the database, the files the backend keeps and the core's
//! own process, as `engine.ts` composes them for the TypeScript supervisor: the runtime's
//! readiness and sign-in (`managedProviderReady`, `checkAgentAuth` with the Codex home's
//! preflight), the keyring's notice (`codexOwnSetupNotices`), the runtime's source, the sandbox
//! (`withAgentSandbox`, `sandboxAvailability`), the turn's attachments, skills and options
//! (`safeTurnAttachments`, `skillsGivenBefore`, `discussionTurnOptions`), the run's process scope,
//! the provider's facts (the core's own `NodeContext`), a side call's row, what a run produced
//! (`postArtifacts`), and the context a turn opens with (`buildTurnContext`).
//!
//! **What is the pack's is asked of the pack.** The section renderers a turn's context carries,
//! the task framing the developer pack adds (`reviewAppendix`, `implementAppendix`), where a
//! stacked dependency stands (`stackedDependencyNotes`) and the repository index's switch the
//! provider cache is keyed on are asked through [`crate::pack::Pack`]'s methods, whose defaults ask
//! Node's pack over the link.
//!
//! **Every call is answered here** (rust/W8.md LE-2). Before `start` has said where the backend
//! keeps its files, the answers read the paths `startMain` names under `<userData>` (boot's
//! `supervisor_start_options`, [`Composition::set_before_start`]); a Codex agent's home, which only
//! the provider host can choose, is refused until then in the supervisor's own words. On a desktop
//! signed in to a record, a side call's row is written here and queued for the record as
//! `sideCallCosts` queues it (`CoreDeviceRecord::queue_side_call`). `EO_COMPOSITION_NODE=1`, which
//! held R2's turn lines to the composition as it was, is gone: nothing asks Node for it any more.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use serde_json::{Map, Value, json};

use super::run_supervisor::{Supervisor, text};
use super::seams::{LocalFuture, Pack};
use super::side_call_slots::AbortSignal;
use crate::core::runtimes::catalog::Runtime;
use crate::core::store::{Outcome, Thrown};

/// The methods of `engine.*` the core answers (all thirteen).
pub const ENGINE_METHODS: [&str; 13] = [
    "isAgentAvailable",
    "checkAuth",
    "dispatchNotices",
    "runtimeSource",
    "withAgentSandbox",
    "safeTurnAttachments",
    "skillsGivenBefore",
    "outOfProjectWords",
    "discussionTurnOptions",
    "processScope",
    "providerFacts",
    "recordSideCall",
    "postArtifacts",
];

/// The core's composition seam: `engine.*` and `context.buildTurnContext` answered here, the rest
/// asked of what stands behind it (the registry's answers, then the packs, then Node).
pub struct Composition {
    inner: Rc<dyn Pack>,
    supervisor: RefCell<Weak<Supervisor>>,
    /// `<userData>`: the module secrets' directory and the attachment store are under it.
    user_data: PathBuf,
    /// The Node the backend runs on and module hosts are launched with (`process.execPath`).
    node_binary: Option<std::ffi::OsString>,
    /// What the answers read of the backend's files where they were named here rather than by
    /// `start` (the replay of `ported-composition.json`).
    given: RefCell<Option<Facts>>,
    /// What they read before `start` has said: the paths `startMain` names under `<userData>`.
    before_start: RefCell<Option<Facts>>,
}

impl Composition {
    pub fn new(
        inner: Rc<dyn Pack>,
        user_data: PathBuf,
        node_binary: Option<std::ffi::OsString>,
    ) -> Self {
        Self {
            inner,
            supervisor: RefCell::new(Weak::new()),
            user_data,
            node_binary,
            given: RefCell::new(None),
            before_start: RefCell::new(None),
        }
    }

    /// Names what the answers read before `start` has said where the backend's files are: the
    /// paths `startMain` (and boot's `supervisor_start_options`) name under `<userData>`.
    pub fn set_before_start(&self, facts: Facts) {
        *self.before_start.borrow_mut() = Some(facts);
    }

    /// Names what the answers read of the backend's files, in place of what `start` said.
    pub fn set_facts(&self, facts: Facts) {
        *self.given.borrow_mut() = Some(facts);
    }

    fn facts(&self, supervisor: &Supervisor) -> Option<Facts> {
        self.given
            .borrow()
            .clone()
            .or_else(|| facts(supervisor))
            .or_else(|| self.before_start.borrow().clone())
    }

    /// Binds the supervisor whose store and providers the answers read.
    pub fn bind(&self, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
    }

    /// What stands behind the composition: the registry's answers, the packs, Node.
    pub fn inner(&self) -> &Rc<dyn Pack> {
        &self.inner
    }

    /// PROTOCOL.md's `node` as the core says it (rust/W8.md R2): its own environment, working
    /// directory and home, the Node it launches module hosts with, the search PATH, and the `eo`
    /// and supervisor binaries chosen as `startMain` chooses them.
    pub fn own_node_context(&self) -> Value {
        let server = self
            .supervisor
            .borrow()
            .upgrade()
            .and_then(|supervisor| supervisor.providers().ok())
            .map(|providers| providers.context.eo_mcp_server_path.clone())
            .filter(|path| !path.is_empty());
        self.node_context_for(server.as_deref())
    }

    /// The same, with the `eo` server's script named (`core.supervisor.start`'s `eoMcpServerPath`).
    pub fn node_context_for(&self, server: Option<&str>) -> Value {
        super::node_context::own_node_context(self.node_binary.as_deref(), server)
    }
}

impl Pack for Composition {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        cancel: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        if let Some(supervisor) = self.supervisor.borrow().upgrade() {
            let answered = match kind {
                "engine" => answer_engine(self, &supervisor, method, &args),
                "context" if method == "buildTurnContext" => {
                    Some(super::turn_context::build_turn_context(
                        Rc::clone(&supervisor),
                        Rc::clone(&self.inner),
                        args.clone(),
                    ))
                }
                _ => None,
            };
            if let Some(answered) = answered {
                return answered;
            }
        }
        self.inner.call(kind, method, args, cancel)
    }
}

fn ready(answer: Result<Value, String>) -> LocalFuture<Result<Value, String>> {
    Box::pin(std::future::ready(answer))
}

fn thrown(error: Thrown) -> String {
    error.0
}

/// `requireItem(db, itemId)`.
pub(crate) fn require_item(supervisor: &Supervisor, id: &Value) -> Result<Value, String> {
    let named = js_string(id);
    supervisor
        .get_item(&named)
        .map_err(thrown)?
        .ok_or_else(|| format!("item {named} not found"))
}

/// `requireAgent(db, agentId)`.
pub(crate) fn require_agent(supervisor: &Supervisor, id: &Value) -> Result<Value, String> {
    let named = js_string(id);
    supervisor
        .get_agent(&named)
        .map_err(thrown)?
        .ok_or_else(|| format!("agent {named} not found"))
}

/// `String(value)` for what the core sends.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `runsOn(agent, item)`: a preview runs on `fake` (EO-313).
fn runs_on(agent: &Value, item: &Value) -> Value {
    if item["previewAt"].is_null() {
        agent.clone()
    } else {
        let mut running = agent.clone();
        running["provider"] = json!("fake");
        running
    }
}

/// `inheritsAmbientConfig(agent.config)`: the agent runs with the person's own Codex setup.
fn inherits_ambient_config(agent: &Value) -> bool {
    agent["config"]["inheritAmbientConfig"] == true
}

/// What the answers read of the backend's files, once `start` has said where they are.
#[derive(Clone)]
pub struct Facts {
    pub runtime_root: String,
    pub codex_home_roots: Option<Vec<String>>,
    /// `hasApiKey(apiKeys, "claude")`, read when asked; none where no directory was named.
    pub claude_api_key: Option<crate::core::providers::client::ApiKeyFn>,
    pub managed_enabled: crate::core::providers::engine::ManagedEnabledFn,
    /// The home and environment a sandbox's paths are read from; this process's where none.
    pub surroundings: Option<Rc<super::agent_sandbox::Surroundings>>,
}

fn facts(supervisor: &Supervisor) -> Option<Facts> {
    let providers = supervisor.providers().ok()?;
    let context = &providers.context;
    Some(Facts {
        runtime_root: context.runtime_root.clone(),
        codex_home_roots: context.codex_home_roots.clone(),
        claude_api_key: context.api_keys.as_ref().map(|(_, read)| Rc::clone(read)),
        managed_enabled: Rc::clone(&context.managed_enabled),
        surroundings: None,
    })
}

/// `runtimePathFor(agent.provider, runtimeRoot, db, configuredExecutablePath(agent))`, with
/// whether it is the agent's own executable or EO's managed copy (`resolveRuntime`'s `source`).
fn resolved_runtime(facts: &Facts, agent: &Value) -> Outcome<Option<(String, &'static str)>> {
    let provider = text(agent, "provider");
    let configured = crate::core::providers::engine::configured_executable_path(agent);
    let path = crate::core::providers::engine::runtime_path_for(
        provider,
        &facts.runtime_root,
        facts.managed_enabled.as_ref(),
        configured.as_deref(),
    )?;
    Ok(path.map(|path| {
        let source = if configured.is_some() {
            "configured"
        } else {
            "cache"
        };
        (path, source)
    }))
}

/// One `engine.*` answer, or `None` for Node.
fn answer_engine(
    composition: &Composition,
    supervisor: &Rc<Supervisor>,
    method: &str,
    args: &Value,
) -> Option<LocalFuture<Result<Value, String>>> {
    let me = supervisor.as_ref();
    match method {
        "isAgentAvailable" => {
            let facts = composition.facts(me)?;
            Some(ready(require_agent(me, &args["agentId"]).and_then(
                |agent| is_agent_available(&facts, &agent).map(Value::Bool),
            )))
        }
        "checkAuth" => {
            let facts = composition.facts(me)?;
            Some(check_auth(Rc::clone(supervisor), facts, args.clone()))
        }
        "dispatchNotices" => {
            let facts = composition.facts(me)?;
            Some(ready(require_agent(me, &args["agentId"]).map(|agent| {
                if facts.codex_home_roots.is_none() {
                    return json!([]);
                }
                Value::Array(
                    codex_own_setup_notices(&composition.own_node_context(), &agent)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                )
            })))
        }
        "runtimeSource" => {
            let facts = composition.facts(me)?;
            Some(ready((|| {
                let agent = require_agent(me, &args["agentId"])?;
                let item = require_item(me, &args["itemId"])?;
                let running = runs_on(&agent, &item);
                if Runtime::of(text(&running, "provider")).is_none() {
                    return Ok(Value::Null);
                }
                Ok(match resolved_runtime(&facts, &running).map_err(thrown)? {
                    Some((_, "cache")) => json!("managed"),
                    Some((_, source)) => json!(source),
                    None => Value::Null,
                })
            })()))
        }
        "withAgentSandbox" => {
            let facts = composition.facts(me)?;
            Some(super::agent_sandbox::with_agent_sandbox(
                Rc::clone(supervisor),
                facts.runtime_root,
                facts.managed_enabled,
                facts.surroundings,
                args.clone(),
            ))
        }
        "safeTurnAttachments" => Some(ready(Ok(safe_turn_attachments(&args["attachments"])))),
        "skillsGivenBefore" => Some(ready(
            skills_given_before(me, &js_string(&args["runId"])).map_err(thrown),
        )),
        "outOfProjectWords" => Some(ready(out_of_project_words(me, args))),
        "discussionTurnOptions" => Some(ready(discussion_turn_options(
            me,
            &composition.user_data.join("module-secrets"),
            args,
        ))),
        "processScope" => Some(ready(process_scope(me, args).map_err(thrown))),
        "providerFacts" => {
            let node = composition.own_node_context();
            // The developer pack's switch the provider cache is keyed on: the pack's to say.
            let asked = composition
                .inner
                .call("pack", "intelligenceFingerprint", json!({}), None);
            Some(Box::pin(async move {
                let intelligence = asked.await?;
                Ok(json!({ "node": node, "intelligence": intelligence }))
            }))
        }
        "recordSideCall" => Some(ready(record_side_call(me, args).map_err(thrown))),
        "postArtifacts" => Some(super::post_artifacts::post_artifacts(
            Rc::clone(supervisor),
            composition.user_data.join("attachments"),
            args.clone(),
        )),
        _ => None,
    }
}

// ── The runtime: readiness, sign-in, source ─────────────────────────────────────────────────

/// `options.provider ? true : managedProviderReady({ root, db, configuredPath }, agent.provider)`:
/// no provider is handed in under the core.
fn is_agent_available(facts: &Facts, agent: &Value) -> Result<bool, String> {
    let provider = text(agent, "provider");
    let Some(runtime) = Runtime::of(provider) else {
        return Ok(true);
    };
    if resolved_runtime(facts, agent).map_err(thrown)?.is_none() {
        return Ok(false);
    }
    Ok(runtime != Runtime::Claude
        || crate::core::runtimes::catalog::CLAUDE_SDK
            .resolve(Path::new(&facts.runtime_root))
            .is_some())
}

/// `runtimeAuth({ provider, executablePath, storedKey })`: the runtime manager's cache where the
/// core owns `runtimes`, else a probe of its own.
fn runtime_auth(
    supervisor: &Rc<Supervisor>,
    runtime: Runtime,
    executable_path: Option<String>,
    stored_key: bool,
) -> LocalFuture<Value> {
    let core = supervisor.core.upgrade();
    let timers = std::sync::Arc::clone(&supervisor.timers);
    Box::pin(async move {
        if let Some(core) = core.filter(|core| core.owns.has(crate::core::runtimes::NAME)) {
            let asked = core
                .call(
                    "core.runtimes.auth",
                    json!({ "provider": runtime.id(), "executablePath": executable_path, "storedKey": stored_key }),
                )
                .await;
            if let Ok(answer) = asked {
                return answer;
            }
        }
        crate::core::runtimes::auth::probe_runtime_auth(
            runtime,
            executable_path.as_deref(),
            stored_key,
            timers.as_ref(),
        )
        .await
    })
}

/// `checkAgentAuth(agent, runtimeRoot, db, apiKeys, codexHomeRoots, itemId?)`.
fn check_auth(
    supervisor: Rc<Supervisor>,
    facts: Facts,
    args: Value,
) -> LocalFuture<Result<Value, String>> {
    Box::pin(async move {
        let agent = require_agent(&supervisor, &args["agentId"])?;
        let provider = text(&agent, "provider");
        let executable_path = resolved_runtime(&facts, &agent)
            .map_err(thrown)?
            .map(|(path, _)| path);
        // `checkRuntimeAuth`: `fake`, and anything else that runs in-process, is signed in.
        let Some(runtime) = Runtime::of(provider) else {
            return Ok(json!({ "ok": true }));
        };
        let stored_key = runtime == Runtime::Claude
            && facts
                .claude_api_key
                .as_ref()
                .is_some_and(|read| read().is_some());
        let auth = runtime_auth(&supervisor, runtime, executable_path.clone(), stored_key).await;
        if auth["state"] == "signed_out" {
            let where_ = executable_path.as_deref().map_or_else(String::new, |path| {
                format!(" The copy EO resolved is `{path}`.")
            });
            return Ok(json!({
                "ok": false,
                "reason": format!(
                    "{} is not signed in, so {} has nothing to run with.{where_} Sign it in from Agents → Runtimes.",
                    runtime.label(),
                    text(&agent, "name")
                ),
                "signedOut": { "runtime": runtime.id(), "executablePath": executable_path },
            }));
        }
        let Some(roots) = facts.codex_home_roots.clone() else {
            return Ok(json!({ "ok": true }));
        };
        if runtime != Runtime::Codex || inherits_ambient_config(&agent) {
            return Ok(json!({ "ok": true }));
        }
        let providers = supervisor.providers().map_err(thrown)?;
        let card = runtime_auth(&supervisor, Runtime::Codex, executable_path, false);
        let item_id = args["itemId"].as_str().map(str::to_owned);
        crate::core::providers::engine::codex_home_preflight(
            &providers.context.client,
            Rc::clone(&providers.context.unported),
            &agent,
            &roots,
            async move { card.await["state"].as_str().unwrap_or("unknown").to_owned() },
            item_id.as_deref(),
        )
        .await
    })
}

/// `personCodexHome()`: `CODEX_HOME` resolved against the working directory, else `~/.codex`.
fn person_codex_home(node: &Value) -> String {
    let named = node["env"]["CODEX_HOME"]
        .as_str()
        .map(|named| crate::ported::js_trim(named).to_owned())
        .filter(|named| !named.is_empty());
    match named {
        Some(named) => Path::new(node["cwd"].as_str().unwrap_or_default())
            .join(named)
            .to_string_lossy()
            .into_owned(),
        None => Path::new(node["home"].as_str().unwrap_or_default())
            .join(".codex")
            .to_string_lossy()
            .into_owned(),
    }
}

fn code_span(text: &str) -> String {
    desktop_codespan_rs::port::code_span(text.to_owned()).unwrap_or_else(|_| text.to_owned())
}

/// `codexOwnSetupNotices(agent)`: the note a locked-down Codex agent's dispatch carries when it
/// runs with the person's own setup after all (EO-378).
fn codex_own_setup_notices(node: &Value, agent: &Value) -> Vec<String> {
    if text(agent, "provider") != "codex" || inherits_ambient_config(agent) {
        return Vec::new();
    }
    let home = person_codex_home(node);
    if !super::side_calls::sign_in_in_keyring(&home) {
        return Vec::new();
    }
    let name = text(agent, "name");
    let config = Path::new(&home)
        .join("config.toml")
        .to_string_lossy()
        .into_owned();
    vec![format!(
        "Codex is set to keep your sign-in in your operating system's keyring, which EO cannot carry into a Codex home of {name}'s own, so {name} runs with your own Codex setup in {}: its config.toml, AGENTS.md, skills and MCP servers reach the agent, not only what is attached to it in EO. To lock it down, set cli_auth_credentials_store = \"file\" in {} and sign in to Codex again.",
        code_span(&home),
        code_span(&config)
    )]
}

// ── A turn's attachments, skills, words and options ─────────────────────────────────────────

/// `safeTurnAttachments(attachments)`: a comment's files as a turn is handed them.
pub(crate) fn safe_turn_attachments(attachments: &Value) -> Value {
    Value::Array(
        attachments
            .as_array()
            .into_iter()
            .flatten()
            .filter(|attachment| eo_js::Js::of(&attachment["id"]).truthy())
            .map(|attachment| {
                let or = |key: &str, fallback: &str| match attachment.get(key) {
                    None | Some(Value::Null) => json!(fallback),
                    Some(value) => value.clone(),
                };
                let mut out = Map::new();
                for key in ["id", "kind", "name", "mimeType", "size"] {
                    if let Some(value) = attachment.get(key) {
                        out.insert(key.into(), value.clone());
                    }
                }
                out.insert("origin".into(), or("origin", "eo"));
                out.insert(
                    "synchronizationState".into(),
                    or("synchronizationState", "local"),
                );
                Value::Object(out)
            })
            .collect(),
    )
}

/// `skillsGivenBefore(db, runId)`: what the run was given, by the `skills_delivered` event it
/// wrote first, each skill named as it is now.
pub(crate) fn skills_given_before(supervisor: &Supervisor, run_id: &str) -> Outcome<Value> {
    use rusqlite::OptionalExtension;
    supervisor.store.read(|connection| {
        let payload: Option<rusqlite::types::Value> = connection
            .query_row(
                "select payload from run_events where type = 'skills_delivered' and run_id = ?1 order by seq limit 1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(payload) = payload else {
            return Ok(json!([]));
        };
        let parsed = match payload {
            rusqlite::types::Value::Text(text) => match serde_json::from_str::<Value>(&text) {
                Ok(parsed) => parsed,
                Err(error) => {
                    return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(error)));
                }
            },
            _ => return Ok(json!([])),
        };
        let strings = |value: Option<&Value>| -> Option<Vec<String>> {
            value?
                .as_array()?
                .iter()
                .map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        };
        // `SkillsDeliveredEventSchema.safeParse`.
        let changes_fit = match parsed.get("changes") {
            None => true,
            Some(changes) => ["added", "changed", "removed"]
                .iter()
                .all(|key| strings(changes.get(*key)).is_some()),
        };
        let (Some(slugs), Some(ids)) = (strings(parsed.get("slugs")), strings(parsed.get("skillIds")))
        else {
            return Ok(json!([]));
        };
        let hashes = match parsed.get("contentHashes") {
            None => Some(None),
            Some(hashes) => strings(Some(hashes)).map(Some),
        };
        let (Some(hashes), true, true) = (hashes, parsed["type"] == "skills_delivered", changes_fit)
        else {
            return Ok(json!([]));
        };
        let mut given = Vec::new();
        for (index, slug) in slugs.iter().enumerate() {
            let skill: Option<(Option<String>, Option<String>)> = match ids.get(index) {
                None => None,
                Some(id) => connection
                    .query_row(
                        "select name, description from skills where id = ?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?,
            };
            let (name, description) = skill.unwrap_or((None, None));
            given.push(json!({
                "slug": slug,
                "name": name.unwrap_or_else(|| slug.clone()),
                "description": description.unwrap_or_default(),
                "contentHash": hashes.as_ref().and_then(|hashes| hashes.get(index)).cloned(),
            }));
        }
        Ok(Value::Array(given))
    })
}

/// What the dispatch's refusal says of an agent working outside its project.
fn out_of_project_words(supervisor: &Supervisor, args: &Value) -> Result<Value, String> {
    let agent = require_agent(supervisor, &args["agentId"])?;
    let item = require_item(supervisor, &args["itemId"])?;
    let project_name = |id: &Value| -> Result<Option<Value>, String> {
        if id.is_null() {
            return Ok(None);
        }
        let project = supervisor
            .ask("getProject", vec![id.clone()])
            .map_err(thrown)?;
        Ok((!project.is_null()).then(|| project["name"].clone()))
    };
    Ok(json!({
        "agentName": agent["name"],
        "agentProject": project_name(&agent["projectId"])?.unwrap_or_else(|| json!("another")),
        "itemProject": project_name(&item["projectId"])?.unwrap_or(Value::Null),
    }))
}

/// `remainingBudgetCents(itemId)`: the least of what the item and the day have left, or none.
fn remaining_budget_cents(supervisor: &Supervisor, item_id: &str) -> Outcome<Option<f64>> {
    let guards = supervisor.read_guards()?;
    let store = supervisor.store.as_ref();
    let mut remaining: Option<f64> = None;
    if let Some(per_item) = guards["perItemBudgetCents"].as_f64() {
        remaining = Some(per_item - super::budgets::sum_cost_cents_for_item(store, item_id)?);
    }
    if let Some(daily) = guards["dailyBudgetCents"].as_f64() {
        let today = daily
            - super::budgets::sum_cost_cents_since(
                store,
                super::budgets::start_of_day(supervisor.now()),
            )?;
        remaining = Some(remaining.map_or(today, |remaining| remaining.min(today)));
    }
    Ok(remaining.map(|remaining| remaining.max(0.0)))
}

/// A JavaScript number as JSON: whole numbers as integers.
fn js_number(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9.0e15 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

/// `discussionTurnOptions`: deltas streamed, a chat's own settings, the budget left, the skills'
/// scope, the step's environment and the turn's item.
fn discussion_turn_options(
    supervisor: &Supervisor,
    secrets: &Path,
    args: &Value,
) -> Result<Value, String> {
    let item = require_item(supervisor, &args["itemId"])?;
    let agent = require_agent(supervisor, &args["agentId"])?;
    let conversation =
        crate::core::roles::prompts::conversation_turn_options(&item).map_err(thrown)?;
    let mut conversation = conversation.as_object().cloned().unwrap_or_default();
    let is_chat = !conversation.is_empty();
    let suggest = conversation.shift_remove("suggestNextMessage");
    let remaining =
        if !item["previewAt"].is_null() || Supervisor::is_system_agent(&agent) || is_chat {
            None
        } else {
            remaining_budget_cents(supervisor, text(&item, "id")).map_err(thrown)?
        };
    let scope = {
        let (answers, store) = supervisor.deps();
        crate::core::trials::step_modes::step_scope_for(
            crate::core::unported::Deps::new(store, &answers),
            &item,
            item.get("stepId"),
        )
        .map_err(thrown)?
    };
    let step_id = scope["stepId"].as_str();
    let trial_scope = scope["trialScope"].as_str();
    let environment = crate::ported::secrets::agent_run_variables(secrets, step_id, trial_scope);
    let withheld = match (trial_scope, step_id) {
        (Some(trial), Some(step)) => {
            crate::ported::secrets::redirect_withheld_variables(secrets, step, trial)
        }
        _ => Vec::new(),
    };
    let step = text(&item, "stepId");
    let turn_item = !(step == super::run_supervisor::ASSIST_STEP
        || step == super::run_supervisor::SCENARIO_STEP);
    let skill_scope = supervisor
        .ask("skillRunScope", vec![item.clone()])
        .map_err(thrown)?;
    let mut options = Map::new();
    options.insert("streamDeltas".into(), json!(true));
    options.extend(conversation);
    if suggest == Some(json!(true)) && Supervisor::is_system_agent(&agent) {
        options.insert("suggestNextMessage".into(), json!(true));
    }
    if let Some(remaining) = remaining {
        options.insert("budgetCents".into(), js_number(remaining));
    }
    options.insert("skillScope".into(), skill_scope);
    if !environment.is_empty() {
        options.insert("environmentVariables".into(), Value::Object(environment));
    }
    if !withheld.is_empty() {
        options.insert("withheldEnvironmentVariables".into(), json!(withheld));
    }
    if turn_item {
        options.insert("itemId".into(), item["id"].clone());
    }
    Ok(Value::Object(options))
}

/// `{ runId, memoryMaxMb }`: the run's process scope with its memory ceiling (EO-738).
fn process_scope(supervisor: &Supervisor, args: &Value) -> Outcome<Value> {
    let guards = supervisor.read_guards()?;
    let memory = eo_process::run_scope::effective_run_memory_max_mb(
        eo_process::run_scope::MemoryGuards {
            run_memory_max_mb: guards["runMemoryMaxMb"].as_f64().map(|mb| mb as u64),
            global_concurrency: guards["globalConcurrency"].as_f64().map_or(1, |n| n as i64),
        },
        eo_process::run_scope::machine_memory_mb(),
    );
    Ok(json!({ "runId": args["runId"], "memoryMaxMb": memory }))
}

/// `recordSideCall(db, { ...row, tokens, fork columns })`: the one row a side call leaves, and on a
/// desktop signed in to a record, the command that tells the record what it cost where the record
/// owns its item (`notifySideCallRecorded` heard by `sideCallCosts`, EO-514).
fn record_side_call(supervisor: &Supervisor, args: &Value) -> Outcome<Value> {
    let totals = &args["totals"];
    let (fork_mode, fork_reason) = fork_columns(&args["fork"]);
    let id = match args.get("id") {
        Some(Value::String(id)) => id.clone(),
        _ => supervisor.store.new_id(),
    };
    let row = [
        json!(id),
        args["purpose"].clone(),
        or_null(&args["projectId"]),
        or_null(&args["itemId"]),
        or_null(&args["runId"]),
        args["backend"].clone(),
        or_null(&args["model"]),
        totals["tokensIn"].clone(),
        totals["tokensOut"].clone(),
        args["costMicrocents"].clone(),
        args["startedAt"].clone(),
        args["durationMs"].clone(),
        args["outcome"].clone(),
        or_null(&args["reason"]),
        or_null(&totals["cacheReadTokens"]),
        or_null(&totals["cacheWriteTokens"]),
        fork_mode,
        fork_reason,
    ];
    supervisor.store.write(|connection| {
        connection.execute(
            "INSERT INTO side_calls (id, purpose, project_id, item_id, run_id, backend, model, tokens_in, tokens_out, cost_microcents, started_at, duration_ms, outcome, reason, cache_read_tokens, cache_write_tokens, fork_mode, fork_fallback_reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            rusqlite::params_from_iter(row.iter().map(crate::core::store::sql::bind)),
        )
    })?;
    if let Some(record) = crate::core::record::device_record::installed() {
        record.queue_side_call(&side_call_row(args, &row[0]))?;
    }
    Ok(Value::Null)
}

/// `value ?? null`.
fn or_null(value: &Value) -> Value {
    if value.is_null() {
        Value::Null
    } else {
        value.clone()
    }
}

/// `forkColumns(fork)`: the fork's mode and fallback, `null` for no fork.
fn fork_columns(fork: &Value) -> (Value, Value) {
    if eo_js::Js::of(fork).truthy() {
        (or_null(&fork["mode"]), or_null(&fork["fallbackReason"]))
    } else {
        (Value::Null, Value::Null)
    }
}

/// The row `recordSideCall` holds for what `engine.recordSideCall` was sent, as the record's
/// command reads it: what was sent but the totals and the fork, the totals' tokens (each cache
/// count `null` where not sent), the fork's columns, and the row's id (`withDefaults`).
pub fn side_call_row(args: &Value, id: &Value) -> Value {
    let (fork_mode, fork_reason) = fork_columns(&args["fork"]);
    let mut row = args.as_object().cloned().unwrap_or_default();
    row.remove("totals");
    row.remove("fork");
    let totals = &args["totals"];
    for key in ["tokensIn", "tokensOut"] {
        match totals.get(key) {
            Some(value) => row.insert(key.into(), value.clone()),
            None => row.remove(key),
        };
    }
    for key in ["cacheReadTokens", "cacheWriteTokens"] {
        row.insert(key.into(), totals.get(key).cloned().unwrap_or(Value::Null));
    }
    row.insert("forkMode".into(), fork_mode);
    row.insert("forkFallbackReason".into(), fork_reason);
    row.insert("id".into(), id.clone());
    Value::Object(row)
}
