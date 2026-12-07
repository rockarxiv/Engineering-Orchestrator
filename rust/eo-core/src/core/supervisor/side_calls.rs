//! The supervisor's side calls (rust/W7D.md, S10a): `engine.ts`'s `sideCallsFor` — the adapter
//! each backend's side calls run on, its small model, the model agents run on when they name none,
//! the sign-in and whether it can reach where side calls run — with one [`SideCaller`] on the
//! supervisor's state; and memory's model calls through it: `memoryForTurn`'s `memory_select`,
//! `extractAfterRun` with `extractMemory`, and `writeMemoryNote`, the door every note an agent or
//! an extraction writes goes through.
//!
//! The adapters run in the provider host (`ProviderHostClient`), the shell's child in a process
//! tree of its own, and each side call's CLI in a tree of the host's (`ClaudeProcesses`), so
//! quitting EO ends it as it ends a turn. A Codex sign-in kept in the operating system's keyring
//! reaches no home of the side calls' own, so EO's memory side calls on Codex are refused as
//! `sign_in_unreachable` before anything is spawned (ARCHITECTURE.md §12.5, EO-509), as there.
//!
//! The memory consolidator (`memory/consolidator.ts`, S10c) is `super::consolidator`, whose calls
//! come through here (`SideCalls::side_call`).

use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::run_supervisor::{Supervisor, opt_text, text};
use super::seams::{LocalFuture, SideCalls};
use super::side_call::{
    SIDE_CALL_ABORT_GRACE_MS, SIDE_CALL_WIND_DOWN_MS, SideCallProvider, SideCallRequest,
    SideCallRuntime, SideCallStream, SideCaller, SideCallerOptions, empty_directory,
};
use super::side_call_slots::{AbortSignal, SideCallSlots, SideCallSlotsOptions};
use crate::core::actor::Core;
use crate::core::memory::answers;
use crate::core::memory::extraction::{self, MEMORY_EXTRACT_SYSTEM};
use crate::core::providers::client::{
    ClaudeOptions, ClaudeProvider, CodexOptions, CodexProvider, HostTurn, TurnOptions,
};
use crate::core::providers::engine::runtime_path_for;
use crate::core::runtimes::catalog::Runtime;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

/// `MEMORY_EXTRACT_TIMEOUT_MS`.
const MEMORY_EXTRACT_TIMEOUT_MS: u64 = 60_000;
/// `MAX_EXTRACTED_NOTES`.
const MAX_EXTRACTED_NOTES: usize = 5;
/// `MEMORY_EXTRACTED_EVENT`.
const MEMORY_EXTRACTED_EVENT: &str = "memory_extracted";

/// A host turn as a side call's stream.
struct HostStream(HostTurn);

impl SideCallStream for HostStream {
    fn next(&self) -> LocalFuture<Option<Result<Value, String>>> {
        let turn = self.0.clone();
        Box::pin(async move {
            turn.next_event()
                .await
                .map(|next| next.map_err(|error| error.message()))
        })
    }

    fn finish(&self) -> LocalFuture<()> {
        let turn = self.0.clone();
        Box::pin(async move {
            let _ = turn.return_turn().await;
        })
    }
}

enum Adapter {
    Claude(ClaudeProvider),
    Codex(CodexProvider),
}

impl SideCallProvider for Adapter {
    fn side_call(&self, opts: TurnOptions) -> Rc<dyn SideCallStream> {
        Rc::new(HostStream(match self {
            Self::Claude(provider) => provider.side_call(&opts),
            Self::Codex(provider) => provider.side_call(&opts),
        }))
    }
}

/// `sideCallsFor(options, runtimeRoot, db, codexHomeRoots)`, on the supervisor's providers.
struct Runtime_ {
    supervisor: Weak<Supervisor>,
    /// `built`: one adapter per backend and executable.
    built: RefCell<Vec<(String, Rc<Adapter>)>>,
    /// `DEFAULT_CLAUDE_SMALL_MODEL`, as the backend says it (`core.supervisor.start`).
    claude_small_model: Rc<RefCell<Option<String>>>,
}

impl Runtime_ {
    fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.upgrade()
    }

    /// `runtimePathFor(backend, runtimeRoot, db, null)`.
    fn executable(&self, supervisor: &Supervisor, backend: &str) -> Option<String> {
        let providers = supervisor.providers().ok()?;
        runtime_path_for(
            backend,
            &providers.context.runtime_root,
            providers.context.managed_enabled.as_ref(),
            None,
        )
        .ok()
        .flatten()
    }

    /// A host ask about a backend's models, answered `None` where it could not be asked.
    fn ask_host(&self, t: &'static str, backend: &str) -> LocalFuture<Option<Value>> {
        let Some(supervisor) = self.supervisor() else {
            return Box::pin(std::future::ready(None));
        };
        let Ok(providers) = supervisor.providers() else {
            return Box::pin(std::future::ready(None));
        };
        let mut args = Map::new();
        args.insert("backend".into(), json!(backend));
        if t == "smallModelDefault" {
            args.insert(
                "claudeDefault".into(),
                json!(*self.claude_small_model.borrow()),
            );
        }
        args.insert(
            "executablePath".into(),
            json!(self.executable(&supervisor, "codex")),
        );
        let client = providers.context.client.clone();
        Box::pin(async move {
            match client.ask(t, args).await {
                Ok(answer) => Some(answer),
                Err(error) => {
                    eprintln!("[eo] the provider host could not answer {t}: {error}");
                    None
                }
            }
        })
    }

    /// `personCodexHome()`, from Node's environment as the backend last said it.
    fn person_codex_home(&self) -> Option<String> {
        let supervisor = self.supervisor()?;
        let node = supervisor.node_context.peek()?;
        let named = node["env"]["CODEX_HOME"]
            .as_str()
            .map(|named| crate::ported::js_trim(named).to_owned())
            .filter(|named| !named.is_empty());
        Some(match named {
            Some(named) => {
                let cwd = node["cwd"].as_str().unwrap_or_default();
                Path::new(cwd).join(named).to_string_lossy().into_owned()
            }
            None => Path::new(node["home"].as_str().unwrap_or_default())
                .join(".codex")
                .to_string_lossy()
                .into_owned(),
        })
    }
}

impl SideCallRuntime for Runtime_ {
    fn provider(&self, backend: &str) -> Option<Rc<dyn SideCallProvider>> {
        Runtime::of(backend)?;
        let supervisor = self.supervisor()?;
        let providers = supervisor.providers().ok()?;
        let executable_path = self.executable(&supervisor, backend);
        let key = json!([backend, executable_path]).to_string();
        if let Some((_, built)) = self.built.borrow().iter().find(|(at, _)| *at == key) {
            return Some(Rc::clone(built) as Rc<dyn SideCallProvider>);
        }
        let context = &providers.context;
        let adapter = if backend == "claude" {
            Adapter::Claude(context.client.register_claude(ClaudeOptions {
                executable_path,
                api_key: context.api_keys.as_ref().map(|(_, read)| Rc::clone(read)),
                ..ClaudeOptions::default()
            }))
        } else {
            // Its own home or none, made ready in the host before each call (EO-477).
            Adapter::Codex(
                context.client.register_codex(CodexOptions {
                    executable_path,
                    side_call_homes: context
                        .codex_home_roots
                        .as_ref()
                        .map(|roots| json!({ "roots": roots })),
                    ..CodexOptions::default()
                }),
            )
        };
        let adapter = Rc::new(adapter);
        self.built.borrow_mut().push((key, Rc::clone(&adapter)));
        Some(adapter as Rc<dyn SideCallProvider>)
    }

    /// `resolveSmallModel(db, backend, sources)`: the person's choice, or the default.
    fn small_model(&self, backend: &str, _signal: AbortSignal) -> LocalFuture<Option<String>> {
        let chosen = self.supervisor().and_then(|supervisor| {
            Runtime::of(backend)?;
            let key = format!("sideCalls.smallModel.{backend}");
            let value = supervisor
                .store
                .read(|connection| {
                    crate::core::repo::settings::get_setting(connection, &key, &Value::Null)
                })
                .ok()?;
            value
                .as_str()
                .map(|chosen| crate::ported::js_trim(chosen).to_owned())
                .filter(|chosen| !chosen.is_empty())
        });
        if let Some(chosen) = chosen {
            return Box::pin(std::future::ready(Some(chosen)));
        }
        let asked = self.ask_host("smallModelDefault", backend);
        Box::pin(async move {
            asked
                .await
                .and_then(|answer| answer["model"].as_str().map(str::to_owned))
        })
    }

    fn default_model(
        &self,
        backend: &str,
        _signal: AbortSignal,
    ) -> Option<LocalFuture<Option<String>>> {
        let asked = self.ask_host("defaultAgentModel", backend);
        Some(Box::pin(async move {
            asked
                .await
                .and_then(|answer| answer.as_str().map(str::to_owned))
        }))
    }

    /// `sideCallSignedIn(backend, executablePath, claudeKeyHeld, signal)`: the core's cached
    /// answer when it is fresh, else a probe of the call's own.
    fn signed_in(&self, backend: &str, _signal: AbortSignal) -> Option<LocalFuture<bool>> {
        let Some(runtime) = Runtime::of(backend) else {
            return Some(Box::pin(std::future::ready(true)));
        };
        let supervisor = self.supervisor()?;
        let executable_path = self.executable(&supervisor, backend);
        let stored_key = runtime == Runtime::Claude
            && supervisor.providers().ok().is_some_and(|providers| {
                providers
                    .context
                    .api_keys
                    .as_ref()
                    .is_some_and(|(_, read)| read().is_some())
            });
        let core = supervisor.core.upgrade();
        let timers = Arc::clone(&supervisor.timers);
        Some(Box::pin(async move {
            let cached = match &core {
                Some(core) if core.owns.has(crate::core::runtimes::NAME) => core
                    .call(
                        "core.runtimes.cached",
                        json!({ "provider": runtime.id(), "executablePath": executable_path, "storedKey": stored_key }),
                    )
                    .await
                    .ok(),
                _ => None,
            };
            let answer = match cached {
                Some(cached) if cached["state"] != "unknown" => cached,
                _ => {
                    crate::core::runtimes::auth::probe_runtime_auth(
                        runtime,
                        executable_path.as_deref(),
                        stored_key,
                        timers.as_ref(),
                    )
                    .await
                }
            };
            answer["state"] != "signed_out"
        }))
    }

    /// `sideCallSignInUnreachable(backend)`: Codex's sign-in in the keyring, or on `auto`.
    fn sign_in_unreachable(&self, backend: &str) -> Option<String> {
        if backend != "codex" {
            return None;
        }
        let person_home = self.person_codex_home()?;
        sign_in_in_keyring(&person_home).then(|| side_call_keyring_refusal(&person_home))
    }
}

/// `codexCredentialStore(personHome)`: `cli_auth_credentials_store` before the first table of
/// the person's `config.toml`, lower-cased; `file` where it says nothing.
fn credential_store(text: Option<&str>) -> String {
    let Some(text) = text else {
        return "file".into();
    };
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim_start_matches(eo_js::is_js_whitespace);
        if trimmed.starts_with('[') {
            break;
        }
        let Some(rest) = trimmed.strip_prefix("cli_auth_credentials_store") else {
            continue;
        };
        let rest = rest.trim_start_matches(eo_js::is_js_whitespace);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches(eo_js::is_js_whitespace);
        if !rest.starts_with(['"', '\'']) {
            continue;
        }
        let inner = &rest[1..];
        let Some(end) = inner.find(['"', '\'']) else {
            continue;
        };
        return crate::ported::js_trim(&inner[..end]).to_lowercase();
    }
    "file".into()
}

/// `signInIsInKeyring(personHome)`.
pub fn sign_in_in_keyring(person_home: &str) -> bool {
    let text = std::fs::read_to_string(Path::new(person_home).join("config.toml")).ok();
    matches!(
        credential_store(text.as_deref()).as_str(),
        "keyring" | "auto"
    )
}

/// `sideCallKeyringRefusal(personHome)`.
pub fn side_call_keyring_refusal(person_home: &str) -> String {
    let config = Path::new(person_home)
        .join("config.toml")
        .to_string_lossy()
        .into_owned();
    let span = desktop_codespan_rs::port::code_span(config.clone()).unwrap_or(config);
    format!(
        "EO's memory calls on Codex — choosing which memory an agent is given, writing notes from its runs, and tidying them — run only in a Codex home of their own, and your Codex is set to keep its sign-in in your operating system's keyring (`keyring` or `auto`), which no other home can reach. Running them in your own Codex home would hand them your own MCP servers and settings, so this call was not made. To make these calls, set cli_auth_credentials_store = \"file\" in {span} and sign in to Codex again."
    )
}

/// The supervisor's `SideCalls` seam: the side caller, made when the supervisor is.
pub struct SupervisorSideCalls {
    supervisor: RefCell<Weak<Supervisor>>,
    caller: RefCell<Option<Rc<SideCaller>>>,
    claude_small_model: Rc<RefCell<Option<String>>>,
}

impl SupervisorSideCalls {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            supervisor: RefCell::new(Weak::new()),
            caller: RefCell::new(None),
            claude_small_model: Rc::new(RefCell::new(None)),
        })
    }

    /// `DEFAULT_CLAUDE_SMALL_MODEL`, which the backend names when it starts the supervisor.
    pub fn set_claude_small_model(&self, model: Option<String>) {
        *self.claude_small_model.borrow_mut() = model;
    }

    /// What [`Self::set_claude_small_model`] was told.
    pub fn claude_small_model(&self) -> Option<String> {
        self.claude_small_model.borrow().clone()
    }

    /// The side caller on `supervisor`, and the side calls' global slots counted beside its runs
    /// (`createSideCallSlots`, EO-477): what a run holds, and a slot given back a tick.
    pub fn bind(&self, core: &Rc<Core>, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
        let weak = Rc::downgrade(supervisor);
        let limit = {
            let weak = weak.clone();
            Box::new(move || {
                weak.upgrade()
                    .and_then(|supervisor| supervisor.limits().ok())
                    .and_then(|limits| limits["globalConcurrency"].as_f64())
                    .unwrap_or(1.0)
            })
        };
        let busy = {
            let weak = weak.clone();
            Box::new(move || {
                #[expect(clippy::cast_precision_loss, reason = "a count of slots")]
                weak.upgrade()
                    .and_then(|supervisor| supervisor.slots.slots_of_runs(&supervisor.store).ok())
                    .map_or(0.0, |busy| busy as f64)
            })
        };
        let on_release = {
            let weak = weak.clone();
            Box::new(move || {
                if let Some(supervisor) = weak.upgrade() {
                    supervisor.notify_state_change(false);
                }
            }) as Box<dyn Fn()>
        };
        let slots = SideCallSlots::new(
            SideCallSlotsOptions {
                limit,
                busy,
                poll_ms: None,
                on_release: Some(on_release),
            },
            Arc::clone(&core.timers),
        );
        supervisor.slots.set_side_calls(Rc::new(slots.clone()));
        let runtime = Rc::new(Runtime_ {
            supervisor: weak.clone(),
            built: RefCell::new(Vec::new()),
            claude_small_model: Rc::clone(&self.claude_small_model),
        });
        let reading = |weak: &Weak<Supervisor>| weak.clone();
        let options = SideCallerOptions {
            runtime,
            guards: {
                let weak = reading(&weak);
                Rc::new(move || {
                    let supervisor = gone(&weak)?;
                    let guards = supervisor.read_guards()?;
                    Ok((
                        guards["perItemBudgetCents"].as_f64(),
                        guards["dailyBudgetCents"].as_f64(),
                    ))
                })
            },
            spent_today: {
                let weak = reading(&weak);
                Rc::new(move |now| {
                    let supervisor = gone(&weak)?;
                    super::budgets::sum_cost_cents_since(
                        &supervisor.store,
                        super::budgets::start_of_day(now),
                    )
                })
            },
            spent_on_item: {
                let weak = reading(&weak);
                Rc::new(move |item_id| {
                    let supervisor = gone(&weak)?;
                    super::budgets::sum_cost_cents_for_item(&supervisor.store, item_id)
                })
            },
            run_item: {
                let weak = reading(&weak);
                Rc::new(move |run_id| {
                    let supervisor = gone(&weak)?;
                    Ok(supervisor
                        .get_run(run_id)?
                        .and_then(|run| opt_text(&run, "itemId").map(str::to_owned)))
                })
            },
            // `recordSideCall(db, row)`: the backend's write while a Node listener remains (the
            // organisation's outbound queue hears it there), as the learning review's spend is.
            record: {
                let weak = reading(&weak);
                Rc::new(move |row| {
                    let weak = weak.clone();
                    Box::pin(async move {
                        let supervisor = weak
                            .upgrade()
                            .ok_or_else(|| "the supervisor has gone".to_owned())?;
                        supervisor
                            .pack("engine", "recordSideCall", row)
                            .await
                            .map(|_| ())
                            .map_err(|error| error.0)
                    })
                })
            },
            quota: {
                let weak = reading(&weak);
                Rc::new(move |event| {
                    if let Some(supervisor) = weak.upgrade() {
                        supervisor.seams.guards.quota(event);
                    }
                })
            },
            slots: Some(slots),
            now: {
                let store = Rc::clone(&supervisor.store);
                Rc::new(move || store.now())
            },
            timers: Arc::clone(&core.timers),
            work_directory: Rc::new(empty_directory),
            wind_down_ms: SIDE_CALL_WIND_DOWN_MS,
            abort_grace_ms: SIDE_CALL_ABORT_GRACE_MS,
        };
        *self.caller.borrow_mut() = Some(SideCaller::new(options));
    }

    fn parts(&self) -> Option<(Rc<Supervisor>, Rc<SideCaller>)> {
        let supervisor = self.supervisor.borrow().upgrade()?;
        let caller = self.caller.borrow().clone()?;
        Some((supervisor, caller))
    }
}

fn gone(weak: &Weak<Supervisor>) -> Outcome<Rc<Supervisor>> {
    weak.upgrade()
        .ok_or_else(|| Thrown("the supervisor has gone".into()))
}

/// A request named as the TypeScript passes one (`deliverMemory`'s), made a side call's.
fn request_of(asked: &Value) -> Result<SideCallRequest, String> {
    let schema = answers::named(text(asked, "schema"))
        .ok_or_else(|| format!("no answer schema is named {}", text(asked, "schema")))?;
    let mut request = SideCallRequest::new(
        text(asked, "purpose"),
        text(asked, "backend"),
        schema,
        text(asked, "system"),
        text(asked, "input"),
        asked["timeoutMs"].as_f64().unwrap_or(0.0).max(0.0) as u64,
    );
    request.item_id = opt_text(asked, "itemId").map(str::to_owned);
    request.project_id = opt_text(asked, "projectId").map(str::to_owned);
    request.inside_run_id = opt_text(asked, "insideRunId").map(str::to_owned);
    Ok(request)
}

impl SideCalls for SupervisorSideCalls {
    fn select_memory(&self, input: Value) -> LocalFuture<Result<Value, String>> {
        let Some((supervisor, caller)) = self.parts() else {
            return Box::pin(std::future::ready(Err(
                "the supervisor has no side caller".to_owned()
            )));
        };
        Box::pin(async move {
            let request = request_of(&input)?;
            supervisor.refresh_node_context().await;
            Ok(caller.side_call(request).await)
        })
    }

    fn abort_all(&self) {
        if let Some(caller) = self.caller.borrow().clone() {
            caller.abort_all();
        }
    }

    fn side_call(&self, request: SideCallRequest) -> LocalFuture<Value> {
        let Some((supervisor, caller)) = self.parts() else {
            return Box::pin(std::future::ready(
                json!({ "ok": false, "reason": "error", "message": "the supervisor has no side caller" }),
            ));
        };
        Box::pin(async move {
            supervisor.refresh_node_context().await;
            caller.side_call(request).await
        })
    }

    fn extract_after_run(&self, run_id: &str, item: &Value, agent: &Value) -> LocalFuture<()> {
        let Some((supervisor, caller)) = self.parts() else {
            return Box::pin(std::future::ready(()));
        };
        let (run_id, item, agent) = (run_id.to_owned(), item.clone(), agent.clone());
        Box::pin(async move {
            supervisor
                .extract_after_run(&caller, &run_id, &item, &agent)
                .await;
        })
    }
}

impl Supervisor {
    /// Node's context for the host's next line, as the backend says it now (`nodeContext()`, read
    /// fresh for every turn the TypeScript built).
    pub(crate) async fn refresh_node_context(&self) {
        match self.pack("engine", "providerFacts", json!({})).await {
            Ok(facts) => self.node_context.set(facts["node"].clone()),
            Err(error) => eprintln!("[eo] Node's context could not be read: {error}"),
        }
    }

    /// `extractAfterRun(runId, item, agent)` (EO-479): one `memory_extract` side call inside the
    /// run, once its row is terminal and its item has moved. Never throws; a failure writes
    /// nothing, is logged, and is not asked again. Skipped while EO shuts down.
    pub(crate) async fn extract_after_run(
        &self,
        caller: &Rc<SideCaller>,
        run_id: &str,
        item: &Value,
        agent: &Value,
    ) {
        if self.state.borrow().shutting_down {
            return;
        }
        let outcome = async {
            let Some(run) = self.get_run(run_id)? else {
                return Ok(None);
            };
            let current = self
                .get_item(text(item, "id"))?
                .unwrap_or_else(|| item.clone());
            let scopes = self.turn_memory_scopes(item)?;
            let backend = self.runs_on_provider(agent, item);
            Ok::<_, Thrown>(Some(
                self.extract_memory(caller, &run, &current, agent, &backend, &scopes)
                    .await,
            ))
        }
        .await;
        let outcome = match outcome {
            Ok(Some(outcome)) => outcome,
            Ok(None) => return,
            Err(error) => {
                eprintln!("[eo] memory was not extracted from run {run_id}: {error}");
                return;
            }
        };
        if text(&outcome, "kind") == "failed" {
            eprintln!(
                "[eo] memory was not extracted from run {run_id}: {}: {}",
                text(&outcome, "reason"),
                text(&outcome, "message")
            );
        }
        let event = extraction::extraction_event(&outcome);
        if event.is_object()
            && event.get("type").is_some()
            && let Err(error) =
                self.record
                    .append_run_event(&self.store, run_id, MEMORY_EXTRACTED_EVENT, &event)
        {
            eprintln!(
                "[eo] how memory extraction ended for run {run_id} could not be recorded: {error}"
            );
        }
    }

    /// `extractMemory(input)`: memory extracted from a run that has ended, or why not — an
    /// `ExtractionOutcome`. Never throws.
    async fn extract_memory(
        &self,
        caller: &Rc<SideCaller>,
        run: &Value,
        item: &Value,
        agent: &Value,
        backend: &str,
        scopes: &Value,
    ) -> Value {
        let failed =
            |message: String| json!({ "kind": "failed", "reason": "error", "message": message });
        let asked = (|| -> Outcome<Result<String, Value>> {
            let (answers_, store) = self.deps();
            let deps = Deps::new(store, &answers_);
            let produce = extraction::run_produce(deps, run)?;
            let skip = extraction::extraction_skip(run, item, &produce, scopes)?;
            if !skip.is_null() {
                return Ok(Err(json!({ "kind": "skipped", "reason": skip })));
            }
            let shape = crate::core::roles::reads::spec_shape_of_type(store, item.get("typeId"))?;
            let existing = deps.ask("activeMemoriesIn", vec![scope_list(scopes)])?;
            Ok(Ok(extraction::extraction_input(&json!({
                "agentName": agent["name"],
                "action": run["action"],
                "status": run["status"],
                "resultKey": extraction::reported_result(run)?,
                "item": extraction::extraction_item(item, shape.as_ref())?,
                "produce": produce,
                "humanComments": self.human_comments_since(run, text(agent, "id"))?,
                "scopes": scopes,
                "existing": existing,
            }))))
        })();
        let question = match asked {
            Ok(Ok(question)) => question,
            Ok(Err(skipped)) => return skipped,
            Err(error) => return failed(error.0),
        };
        let project_id = scopes
            .as_array()
            .and_then(|scopes| {
                scopes
                    .iter()
                    .find(|info| info["scope"]["kind"] == "project")
                    .and_then(|info| info["scope"]["id"].as_str())
            })
            .map(str::to_owned);
        let mut request = SideCallRequest::new(
            "memory_extract",
            backend,
            answers::extraction(),
            MEMORY_EXTRACT_SYSTEM,
            &question,
            MEMORY_EXTRACT_TIMEOUT_MS,
        );
        request.item_id = opt_text(item, "id").map(str::to_owned);
        request.project_id = project_id;
        request.inside_run_id = opt_text(run, "id").map(str::to_owned);
        self.refresh_node_context().await;
        let answer = caller.side_call(request).await;
        if answer["ok"] != json!(true) {
            return json!({ "kind": "failed", "reason": answer["reason"], "message": answer["message"] });
        }
        let notes = answer["value"]["notes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if notes.is_empty() {
            return json!({ "kind": "nothing_to_save" });
        }
        match self.write_extracted(run, item, scopes, &notes).await {
            Ok((entry_ids, dropped)) => {
                json!({ "kind": "written", "entryIds": entry_ids, "dropped": dropped })
            }
            Err(error) => failed(error.0),
        }
    }

    /// Each extracted note held to the rules `memory_note` is (invariant 5), and one that says
    /// word for word what its scope already holds dropped unless it names entries it replaces
    /// (EO-594): the ids written, and each refusal's reason.
    async fn write_extracted(
        &self,
        run: &Value,
        item: &Value,
        scopes: &Value,
        notes: &[Value],
    ) -> Outcome<(Vec<Value>, Vec<Value>)> {
        let key = |scope: &Value, body: &str| {
            format!("{}:{}:{body}", text(scope, "kind"), text(scope, "id"))
        };
        let existing = self.ask("activeMemoriesIn", vec![scope_list(scopes)])?;
        let existing = existing.as_array().cloned().unwrap_or_default();
        let mut held: Vec<(String, Vec<String>)> = Vec::new();
        let hold = |held: &mut Vec<(String, Vec<String>)>, entry: &Value| {
            let at = key(&entry["scope"], text(entry, "body"));
            let id = text(entry, "id").to_owned();
            match held.iter_mut().find(|(each, _)| *each == at) {
                Some((_, ids)) => {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                None => held.push((at, vec![id])),
            }
        };
        for entry in &existing {
            hold(&mut held, entry);
        }
        let mut key_of: Vec<(String, String)> = existing
            .iter()
            .map(|entry| {
                (
                    text(entry, "id").to_owned(),
                    key(&entry["scope"], text(entry, "body")),
                )
            })
            .collect();
        let mut entry_ids = Vec::new();
        let mut dropped = Vec::new();
        let run_id = text(run, "id");
        for note in notes.iter().take(MAX_EXTRACTED_NOTES) {
            let checked =
                desktop_memory_rs::port::check_memory_note_args(note.clone(), scopes.clone())
                    .map_err(Thrown)?;
            let ok = checked["ok"] == json!(true);
            let replaces: Vec<String> = checked["replaces"]
                .as_array()
                .map(|ids| {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if ok
                && replaces.is_empty()
                && held
                    .iter()
                    .find(|(at, _)| *at == key(&checked["scope"], text(&checked, "body")))
                    .is_some_and(|(_, ids)| !ids.is_empty())
            {
                dropped.push(json!("Memory already holds this, word for word."));
                continue;
            }
            let written = self
                .write_memory_note(item, run_id, note, scopes, true, None)
                .await?;
            if written["ok"] != json!(true) {
                dropped.push(written["problem"].clone());
                continue;
            }
            let entry = &written["entry"];
            entry_ids.push(entry["id"].clone());
            if ok {
                for id in &replaces {
                    if let Some((_, at)) = key_of.iter().find(|(each, _)| each == id)
                        && let Some((_, ids)) = held.iter_mut().find(|(each, _)| each == at)
                    {
                        ids.retain(|held_id| held_id != id);
                    }
                }
            }
            hold(&mut held, entry);
            key_of.push((
                text(entry, "id").to_owned(),
                key(&entry["scope"], text(entry, "body")),
            ));
        }
        Ok((entry_ids, dropped))
    }

    /// `humanCommentsSince(db, run, agentId)`: what people said on the item since this agent
    /// last ran — all of it where it never ran here before.
    fn human_comments_since(&self, run: &Value, agent_id: &str) -> Outcome<Value> {
        let started = run["startedAt"].as_f64().unwrap_or(f64::INFINITY);
        let mut prior: Vec<Value> = self
            .list_runs_for_item(text(run, "itemId"))?
            .into_iter()
            .filter(|candidate| {
                candidate["id"] != run["id"]
                    && text(candidate, "agentId") == agent_id
                    && candidate["endedAt"]
                        .as_f64()
                        .is_some_and(|ended| ended <= started)
            })
            .collect();
        prior.sort_by(|a, b| {
            let (x, y) = (
                a["endedAt"].as_f64().unwrap_or(0.0),
                b["endedAt"].as_f64().unwrap_or(0.0),
            );
            x.partial_cmp(&y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| text(a, "id").cmp(text(b, "id")))
        });
        let since = prior.last().and_then(|prior| prior["endedAt"].as_f64());
        let comments = self.ask("listCommentsForItem", vec![run["itemId"].clone()])?;
        Ok(Value::Array(
            comments
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|comment| text(comment, "authorType") == "human")
                .filter(|comment| {
                    since.is_none_or(|since| {
                        comment["createdAt"].as_f64().is_some_and(|at| at > since)
                    })
                })
                .map(|comment| json!(format!("a person: {}", text(comment, "body"))))
                .collect(),
        ))
    }

    /// `writeMemoryNote({ record, args, scopes, runId, item, extracted, now, id })`: the note
    /// rules against these scopes, then the record's `writeMemory` — `{ ok, entry }`, or
    /// `{ ok: false, problem }`.
    pub(crate) async fn write_memory_note(
        &self,
        item: &Value,
        run_id: &str,
        args: &Value,
        scopes: &Value,
        extracted: bool,
        id: Option<&str>,
    ) -> Outcome<Value> {
        let checked = desktop_memory_rs::port::check_memory_note_args(args.clone(), scopes.clone())
            .map_err(Thrown)?;
        if checked["ok"] != json!(true) {
            return Ok(json!({ "ok": false, "problem": checked["problem"] }));
        }
        let on_record = self.memory_on_record(item)?;
        let mut request = json!({ "op": "note", "item": item, "runId": run_id, "scope": checked["scope"], "body": checked["body"] });
        if extracted {
            request["extracted"] = json!(true);
        }
        let replaces = checked["replaces"].as_array().cloned().unwrap_or_default();
        if !replaces.is_empty() {
            request["replaces"] = Value::Array(replaces);
            request["scopes"] = scope_list(scopes);
        }
        request["now"] = json!(self.now());
        if let Some(id) = id {
            request["id"] = json!(id);
        }
        // A moved project's memory is its organisation's record's: the device record's
        // `remote.writeMemory`, which sends the run ahead of the note (W8 LB-3). Where this core
        // has no device record to ask, the note is not saved, and the answer says why.
        if on_record {
            let Some(record) = crate::core::record::device_record::installed() else {
                return Ok(json!({
                    "ok": false,
                    "problem": "This project's memory is kept by your organisation's record, which this launch of EO cannot reach, so nothing was saved.",
                }));
            };
            return record.write_memory(&request).await;
        }
        // The local record's `writeMemory`: `applyMemoryWrite(db, request, A_PERSON)`, a throw
        // answered as a note not written.
        let written = {
            let (answers_, store) = self.deps();
            crate::core::memory::writes::apply_memory_write(
                Deps::new(store, &answers_),
                &request,
                &json!({ "type": "person", "personId": null }),
                None,
            )
        };
        Ok(written.unwrap_or_else(|error| {
            json!({ "ok": false, "problem": format!("EO could not write that memory entry: {}", error.0) })
        }))
    }
}

/// The scopes' `scope`s (`scopes.map((info) => info.scope)`).
fn scope_list(scopes: &Value) -> Value {
    Value::Array(
        scopes
            .as_array()
            .map(|scopes| scopes.iter().map(|info| info["scope"].clone()).collect())
            .unwrap_or_default(),
    )
}
