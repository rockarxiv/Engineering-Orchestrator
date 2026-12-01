//! The Codex adapter (`createCodexProvider` in `providers/codex.ts`), ported: one `AgentProvider`
//! per agent, whose turns run their app-servers in this process.
//!
//! The TypeScript builds a turn as a chain of async generators — the skills said first, the hook
//! opened, the client's turn read and mapped, the hook closed, a suggested next message after,
//! the refused calls' effects dropped — and each link does its work only when the reader asks
//! past what it last handed out. Each link here is a `Gen` doing the same work at the same pull.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::app_server::Fake;
use super::client::{
    Client, ClientOptions, ClientTurn, Live, TOO_FEW_COMPLETED_TURNS, TURNS_NOT_COUNTED, TurnSpec,
};
use super::events::{self, PROVIDER};
use super::home::{self, Choice, Person};
use super::hook::{self, Hook, HookRequest, Trust};
use super::options::{self, Adapter, AdminLease, HookDelivery, Reads};
use super::pricing::{model_price, turn_cost_cents};
use super::pull::{Co, Gen, Thrown, message_of, thrown};
use super::schema::{from_strict_answer, strict_output_schema};
use super::skills::{self, Given};
use super::suggest;
use crate::link::Link;
use crate::node::NodeContext;
use crate::text::with_attachment_note;

const BUDGET_WIND_DOWN: Duration = Duration::from_millis(5_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str)
}

fn present(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(|v| !v.is_null())
}

/// Where a turn's Codex home comes from.
enum HomeSource {
    /// None: `CODEX_HOME` as inherited.
    Inherited,
    /// Node's `codexHome` function, asked with Node's reads.
    Node,
    /// An agent's own, chosen here (`readyCodexHome`).
    Agent { roots: Vec<String>, agent: String },
    /// The side calls' own (`sideCallHome`).
    SideCalls { roots: Vec<String> },
}

/// Prewarms whose reads Node is still answering: a turn waits for them before it looks for a
/// warm thread, as the TypeScript's prewarm filled the slot before the turn after it ran.
static SETTING_UP: AtomicUsize = AtomicUsize::new(0);
static SET_UP: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

async fn prewarms_settled() {
    loop {
        // Registered before the count is read, so a prewarm settling in between still wakes it.
        let notified = SET_UP.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if SETTING_UP.load(Ordering::SeqCst) == 0 {
            return;
        }
        notified.await;
    }
}

pub struct CodexProvider {
    id: String,
    link: Arc<Link>,
    executable: Option<String>,
    config: Option<Value>,
    eo_mcp: Option<Value>,
    attached_servers: Vec<Value>,
    attached_skills: Vec<Value>,
    search_nudge: bool,
    hook_command: Option<String>,
    trust_from_node: bool,
    learned_trust: Mutex<HashMap<String, Trust>>,
    home: HomeSource,
    reads_from_node: bool,
    unmapped: bool,
    suggestion_timeout: Duration,
    caches_from_node: bool,
    listing_from_node: bool,
    shutdown_grace_ms: Option<u64>,
    kill_grace_ms: Option<u64>,
    suggesting: Mutex<HashMap<String, watch::Sender<bool>>>,
    me: Mutex<std::sync::Weak<CodexProvider>>,
}

/// One Node turn: its generator, the turn its steer and interrupt reach, and its signals.
pub struct TurnHandle {
    id: String,
    generator: Arc<Gen>,
    /// `refusingCalls`: a turn that refuses calls says nothing of what they would have done.
    refusing: bool,
    live: Arc<Live>,
    aborted: watch::Sender<bool>,
    stop: Option<watch::Sender<bool>>,
    wind_down: watch::Sender<bool>,
    ended: AtomicBool,
    link: Arc<Link>,
}

impl TurnHandle {
    fn end(&self, error: Option<Value>) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        self.live.end();
        let mut line = json!({ "t": "end", "turn": self.id });
        if let Some(error) = error {
            line["error"] = error;
        }
        self.link.send(line);
    }

    /// Node's reader asks for the next event.
    pub fn pull(self: &Arc<Self>) {
        let turn = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match turn.generator.next().await {
                    Some(Ok(event)) => {
                        if turn.refusing && matches!(kind(&event), "skill_loaded" | "file_edit") {
                            continue;
                        }
                        if !turn.ended.load(Ordering::SeqCst) {
                            turn.link
                                .send(json!({ "t": "event", "turn": turn.id, "event": event }));
                        }
                    }
                    Some(Err(error)) => turn.end(Some(error)),
                    None => turn.end(None),
                }
                return;
            }
        });
    }

    /// Node's reader let go (`return()`): the chain's `finally`s run, and what they threw ends it.
    pub fn stop(self: &Arc<Self>) {
        let turn = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = turn.generator.finish().await;
            turn.end(outcome.err());
        });
    }

    pub fn abort(&self) {
        self.aborted.send_replace(true);
    }

    pub fn wind_down(&self) {
        self.wind_down.send_replace(true);
    }

    pub async fn interrupt(&self) {
        if let Some(stop) = &self.stop {
            stop.send_replace(true);
        }
        self.live.interrupt().await;
    }

    pub async fn steer(&self, message: &str, attachments: Option<&Value>) -> bool {
        self.live
            .steer(&with_attachment_note(message, attachments))
            .await
    }
}

/// What a turn needs of its Node turn: who it is, and the stand-in it runs on in a test.
#[derive(Clone)]
pub struct TurnContext {
    pub turn: String,
    pub node: NodeContext,
    pub fake: Option<Fake>,
}

/// `TurnFacts`.
#[derive(Default)]
struct Facts {
    last_request: Option<Value>,
    turn_id: Option<String>,
}

type SharedFacts = Arc<Mutex<Facts>>;

/// One `streamTurn`, owned.
struct Stream {
    client: Arc<Client>,
    resume: Option<String>,
    thread: Map<String, Value>,
    input: String,
    output_schema: Option<Value>,
    aborted: watch::Receiver<bool>,
    live: Arc<Live>,
    hook: Option<Arc<Hook>>,
    stream_deltas: bool,
    warm_key: Option<String>,
    budget_cents: Option<f64>,
    facts: Option<SharedFacts>,
    /// `resumedWith`: an error that says the thread is not there is thrown, not said.
    lost_thrown: bool,
    /// A side call's wind-down, which interrupts the turn once it is reached.
    wind_down: Option<watch::Receiver<bool>>,
}

fn rpc_thrown((error, pids): super::client::TurnFailure) -> Thrown {
    error.to_json(&pids)
}

fn is_fatal_error(event: &Value) -> bool {
    kind(event) == "error" && event.get("fatal").and_then(Value::as_bool) != Some(false)
}

fn kind(event: &Value) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

/// What a `yield` inside `streamTurn` came to, and how its loop ended.
enum Gave {
    On,
    LetGo,
    Lost(String),
    /// Stopped at its budget: said, and over.
    Budget,
}

async fn give(co: &mut Co, event: Value, lost_thrown: bool) -> Gave {
    if lost_thrown && is_fatal_error(&event) {
        let message = event.get("message").and_then(Value::as_str).unwrap_or("");
        if events::is_missing_session(message) {
            return Gave::Lost(message.to_string());
        }
    }
    if co.give(event).await {
        Gave::On
    } else {
        Gave::LetGo
    }
}

/// `lastReadingWhileStopping`: the turn read for a little longer after a budget's interrupt, for
/// what it spent by the time it stopped.
async fn last_reading_while_stopping(
    turn: &mut ClientTurn,
    usage: Value,
    model: Option<String>,
) -> (Value, Option<String>) {
    let mut latest = (usage, model);
    let deadline = tokio::time::Instant::now() + BUDGET_WIND_DOWN;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return latest;
        }
        let Ok(step) = tokio::time::timeout(left, turn.next()).await else {
            return latest;
        };
        let Some(Ok(event)) = step else {
            return latest;
        };
        let model = event
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string);
        match kind(&event) {
            "turn.usage" => {
                latest = (
                    event.get("usage").cloned().unwrap_or(Value::Null),
                    model.or(latest.1),
                )
            }
            "turn.completed" | "turn.failed" => {
                if let Some(usage) = event.get("usage").filter(|u| !u.is_null()) {
                    latest = (usage.clone(), model.or(latest.1));
                }
                return latest;
            }
            _ => {}
        }
    }
}

/// The `refuseCallsExcept` a turn's options name.
fn refuse_except(opts: &Map<String, Value>) -> Option<Vec<String>> {
    opts.get("refuseCallsExcept")
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        })
}

/// `TURN_ALONE`: what a suggestion's fork does not take from the turn it follows.
const TURN_ALONE: &[&str] = &[
    "attachments",
    "warmKey",
    "budgetCents",
    "streamDeltas",
    "streamAnswer",
    "onSkillsSection",
    "onSuggestionSpend",
    "onSuggestionOutcome",
    "suggestNextMessage",
    "signal",
];

impl CodexProvider {
    /// `Date.now()`, Node's clock.
    async fn now(&self) -> f64 {
        self.link
            .ask("now", Value::Null)
            .await
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    }

    /// `streamTurn`: the client's turn read, each event mapped, the hook's interceptions woven in,
    /// a budget held, and the answer said last. `Ok(false)` when the reader let go.
    async fn stream_turn(self: &Arc<Self>, co: &mut Co, stream: Stream) -> Result<bool, Thrown> {
        let hook = stream.hook.clone();
        let interceptions = move || hook.as_ref().map(|h| h.drain()).unwrap_or_default();
        let spec = TurnSpec {
            resume_id: stream.resume.clone(),
            thread: stream.thread.clone(),
            input: stream.input.clone(),
            output_schema: stream.output_schema.as_ref().map(strict_output_schema),
            warm_key: stream.warm_key.clone(),
        };
        prewarms_settled().await;
        let mut turn = ClientTurn::new(
            Arc::clone(&stream.client),
            spec,
            Arc::clone(&stream.live),
            stream.aborted.clone(),
        );
        // `reach`: a side call's wind-down interrupts the turn once it is there.
        if let Some(mut wind_down) = stream.wind_down.clone() {
            let live = Arc::clone(&stream.live);
            tokio::spawn(async move {
                if wind_down.wait_for(|w| *w).await.is_ok() {
                    live.interrupt().await;
                }
            });
        }
        let mut last_message: Option<String> = None;
        let mut pending: Vec<Value> = Vec::new();
        let structured = stream.output_schema.is_some();
        let lost_thrown = stream.lost_thrown;
        let mut read_to_end = false;
        let outcome: Result<Gave, Thrown> = async {
            loop {
                let event = match turn.next().await {
                    None => {
                        read_to_end = true;
                        return Ok(Gave::On);
                    }
                    Some(Err(failure)) => {
                        read_to_end = true;
                        return Err(rpc_thrown(failure));
                    }
                    Some(Ok(event)) => event,
                };
                let model = event.get("model").and_then(Value::as_str).map(str::to_string);
                if kind(&event) == "turn.usage"
                    && let Some(budget) = stream.budget_cents
                    && let Some(price) = model.as_deref().and_then(model_price)
                    && turn_cost_cents(event.get("usage").unwrap_or(&Value::Null), price) >= budget
                {
                    stream.live.interrupt().await;
                    let (usage, model) = last_reading_while_stopping(&mut turn, event.get("usage").cloned().unwrap_or(Value::Null), model).await;
                    let mut said = vec![events::usage_event(&usage, model.as_deref())];
                    said.append(&mut pending);
                    said.extend(interceptions());
                    said.push(json!({ "type": "error", "message": "Codex run stopped at the budget it was given.", "retryable": false, "budget": true }));
                    for event in said {
                        match give(co, event, lost_thrown).await {
                            Gave::On => {}
                            other => return Ok(other),
                        }
                    }
                    return Ok(Gave::Budget);
                }
                if kind(&event) == "turn.completed"
                    && let Some(facts) = &stream.facts
                {
                    let mut facts = lock(facts);
                    if let Some(last) = event.get("lastRequest").filter(|l| !l.is_null()) {
                        facts.last_request = Some(last.clone());
                    }
                    if let Some(id) = event.get("turnId").and_then(Value::as_str).filter(|i| !i.is_empty()) {
                        facts.turn_id = Some(id.to_string());
                    }
                }
                let parsed = self.parsed_stamps(&event).await;
                let (all, recognised) = events::map_thread_event(&event, &|s| parsed.get(s).copied());
                if !recognised {
                    self.unmapped_event(event.clone());
                }
                let mapped: Vec<Value> = if stream.stream_deltas {
                    all
                } else {
                    all.into_iter().filter(|e| kind(e) != "output_delta").collect()
                };
                if kind(&event) == "item.completed"
                    && event.get("item").and_then(|i| i.get("type")).and_then(Value::as_str) == Some("agent_message")
                {
                    last_message = Some(event["item"].get("text").and_then(Value::as_str).unwrap_or("").to_string());
                }
                for mut agent_event in events::with_interceptions(mapped, &mut pending, interceptions()) {
                    if structured && kind(&agent_event) == "output" {
                        agent_event["schemaConstrained"] = json!(true);
                    }
                    match give(co, agent_event, lost_thrown).await {
                        Gave::On => {}
                        other => return Ok(other),
                    }
                }
            }
        }
        .await;
        // `finally { await iterator.return?.() }`.
        if !read_to_end {
            turn.close().await.map_err(rpc_thrown)?;
        }
        match outcome? {
            Gave::On => {}
            Gave::LetGo => return Ok(false),
            Gave::Budget => return Ok(true),
            Gave::Lost(message) => return Err(thrown(message)),
        }
        let mut said = std::mem::take(&mut pending);
        said.extend(interceptions());
        if let Some(message) = last_message {
            let data = match &stream.output_schema {
                Some(schema) => from_strict_answer(
                    &serde_json::from_str::<Value>(&message)
                        .unwrap_or(Value::String(message.clone())),
                    schema,
                ),
                None => json!(message),
            };
            said.push(json!({ "type": "result", "data": data }));
        }
        for event in said {
            match give(co, event, lost_thrown).await {
                Gave::On | Gave::Budget => {}
                Gave::LetGo => return Ok(false),
                Gave::Lost(message) => return Err(thrown(message)),
            }
        }
        Ok(true)
    }
}

/// Pulls `inner` to its end, giving each event on (or not, as `each` says): `Ok(true)` once it is
/// done, `Ok(false)` when this generator's reader let go and the inner one has returned too.
async fn forward(
    co: &mut Co,
    inner: &Gen,
    mut each: impl FnMut(&Value) -> bool,
) -> Result<bool, Thrown> {
    loop {
        match inner.next().await {
            None => return Ok(true),
            Some(Err(error)) => return Err(error),
            Some(Ok(event)) => {
                if !each(&event) {
                    continue;
                }
                if !co.give(event).await {
                    inner.finish().await?;
                    return Ok(false);
                }
            }
        }
    }
}

/// The parts of a turn's options its chain reads, owned.
#[derive(Clone)]
struct Turn {
    context: TurnContext,
    opts: Map<String, Value>,
    given: Arc<Given>,
    live: Arc<Live>,
    signal: watch::Receiver<bool>,
}

impl CodexProvider {
    pub fn new(id: &str, link: Arc<Link>, options: &Value) -> Arc<Self> {
        let get = |k: &str| options.get(k).filter(|v| !v.is_null());
        let flag = |k: &str| get(k).and_then(Value::as_bool) == Some(true);
        let strings = |v: Option<&Value>| -> Vec<String> {
            v.and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let home = if let Some(homes) = get("codexHomes") {
            HomeSource::Agent {
                roots: strings(homes.get("roots")),
                agent: homes
                    .get("agentId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            }
        } else if let Some(homes) = get("sideCallHomes") {
            HomeSource::SideCalls {
                roots: strings(homes.get("roots")),
            }
        } else if flag("codexHome") {
            HomeSource::Node
        } else {
            HomeSource::Inherited
        };
        let provider = Arc::new(Self {
            id: id.to_string(),
            link,
            executable: get("executablePath")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(str::to_string),
            config: get("config").filter(|c| c.is_object()).cloned(),
            eo_mcp: get("eoMcp").filter(|c| c.is_object()).cloned(),
            attached_servers: get("attachedServers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            attached_skills: get("attachedSkills")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            search_nudge: flag("searchNudge"),
            hook_command: get("searchHookCommandPath")
                .and_then(Value::as_str)
                .map(str::to_string),
            trust_from_node: flag("searchHookTrust"),
            learned_trust: Mutex::default(),
            home,
            reads_from_node: flag("reads"),
            unmapped: flag("onUnmappedEvent"),
            suggestion_timeout: Duration::from_millis(
                get("suggestionTimeoutMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(suggest::TIMEOUT_MS),
            ),
            caches_from_node: flag("sideCallModelCaches"),
            listing_from_node: flag("listSideCallModels"),
            shutdown_grace_ms: get("shutdownGraceMs").and_then(Value::as_u64),
            kill_grace_ms: get("killGraceMs").and_then(Value::as_u64),
            suggesting: Mutex::default(),
            me: Mutex::new(std::sync::Weak::new()),
        });
        *lock(&provider.me) = Arc::downgrade(&provider);
        provider
    }

    fn adapter(&self) -> Adapter<'_> {
        Adapter {
            executable: self.executable.as_deref(),
            eo_mcp: self.eo_mcp.as_ref(),
            attached: &self.attached_servers,
        }
    }

    fn inherits_ambient(&self) -> bool {
        self.config
            .as_ref()
            .and_then(|c| c.get("inheritAmbientConfig"))
            .and_then(Value::as_bool)
            == Some(true)
    }

    fn release(&self, lease: &str) {
        self.link.send(json!({ "t": "release", "lease": lease }));
    }

    fn unmapped_event(&self, event: Value) {
        if self.unmapped {
            self.link
                .send(json!({ "t": "codexUnmapped", "provider": self.id, "event": event }));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle(
        &self,
        generator: Arc<Gen>,
        live: Arc<Live>,
        aborted: watch::Sender<bool>,
        stop: Option<watch::Sender<bool>>,
        wind_down: watch::Sender<bool>,
        refusing: bool,
        id: &str,
    ) -> Arc<TurnHandle> {
        Arc::new(TurnHandle {
            id: id.to_string(),
            generator,
            refusing,
            live,
            aborted,
            stop,
            wind_down,
            ended: AtomicBool::new(false),
            link: Arc::clone(&self.link),
        })
    }

    // ─── a client: Node's reads, the home, and the options ───

    /// `clientFor`: the client a turn runs on, with what Node read for it at this moment.
    async fn client_for(
        &self,
        context: &TurnContext,
        opts: &Map<String, Value>,
        hook: Option<&HookDelivery>,
        skill_slugs: &[String],
        sandbox: bool,
    ) -> Result<Arc<Client>, Thrown> {
        let item = text(opts, "itemId");
        let variables = crate::claude::options::without_reserved(opts.get("environmentVariables"));
        let ask_home = matches!(self.home, HomeSource::Node) && !self.inherits_ambient();
        let read = if self.reads_from_node || ask_home {
            let mut args = json!({ "provider": self.id, "turn": context.turn, "variables": variables, "home": ask_home });
            if let Some(directory) = text(opts, "cwd") {
                args["directory"] = json!(directory);
            }
            if let Some(item) = item {
                args["itemId"] = json!(item);
            }
            self.link.ask("codexReads", args).await.map_err(thrown)?
        } else {
            json!({})
        };
        let admin = AdminLease::read(read.get("admin"));
        let reads = Reads {
            admin: admin.clone(),
            values: read
                .get("values")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            withheld: read
                .get("withheld")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        };
        let person = Person::of(&context.node);
        let chosen: Result<Option<String>, String> = if self.inherits_ambient() {
            Ok(None)
        } else {
            match &self.home {
                HomeSource::Inherited => Ok(None),
                HomeSource::Node => {
                    Ok(read.get("home").and_then(Value::as_str).map(str::to_string))
                }
                HomeSource::Agent { roots, agent } => {
                    match home::choose(roots, agent, item, &person).await {
                        Choice::Own { path, .. } => Ok(Some(path)),
                        Choice::Person { .. } => Ok(None),
                        Choice::Unavailable { problem } | Choice::Thrown { message: problem } => {
                            Err(problem)
                        }
                    }
                }
                HomeSource::SideCalls { roots } => {
                    home::side_call_home(roots, &person).await.map(Some)
                }
            }
        };
        let home = match chosen {
            Ok(home) => home,
            Err(problem) => {
                if let Some(admin) = &admin {
                    self.release(&admin.id);
                }
                return Err(thrown(problem));
            }
        };
        let mut turn = opts.clone();
        if !sandbox {
            turn.remove("sandbox");
        }
        let release: Option<super::client::Release> = admin.as_ref().map(|a| {
            let id = a.id.clone();
            let link = Arc::clone(&self.link);
            let once = Arc::new(AtomicBool::new(false));
            Arc::new(move || {
                if !once.swap(true, Ordering::SeqCst) {
                    link.send(json!({ "t": "release", "lease": id }));
                }
            }) as super::client::Release
        });
        let mut built = options::client_options(
            &self.adapter(),
            &reads,
            &turn,
            hook,
            skill_slugs,
            home.as_deref(),
            &context.node,
            release,
        );
        self.finish_options(&mut built, context);
        Ok(Client::new(built, Arc::clone(&self.link)))
    }

    fn finish_options(&self, built: &mut ClientOptions, context: &TurnContext) {
        if let Some(ms) = self.shutdown_grace_ms {
            built.shutdown_grace_ms = ms;
        }
        if let Some(ms) = self.kill_grace_ms {
            built.kill_grace_ms = ms;
        }
        built.fake = context.fake.clone();
        if self.unmapped {
            let link = Arc::clone(&self.link);
            let id = self.id.clone();
            built.on_unmapped = Some(Arc::new(move |notification: Value| {
                link.send(json!({ "t": "codexUnmapped", "provider": id, "event": notification }));
            }));
        }
    }

    // ─── the search hook ───

    /// `trustFor`: what marks this hook trusted, learned once per command.
    async fn trust_for(&self, command: &str, matcher: &str, node: &NodeContext) -> Option<Trust> {
        let key = format!("{matcher}\n{command}");
        if let Some(known) = lock(&self.learned_trust).get(&key).cloned() {
            return Some(known);
        }
        let learned = if self.trust_from_node {
            self.link
                .ask(
                    "codexHookTrust",
                    json!({ "provider": self.id, "command": command, "matcher": matcher }),
                )
                .await
                .ok()
                .as_ref()
                .and_then(Trust::read)
        } else if let Some(executable) = &self.executable {
            hook::probe_trust(
                executable,
                &hook::entries(command, matcher),
                node,
                &self.link,
            )
            .await
        } else {
            None
        };
        if let Some(learned) = &learned {
            lock(&self.learned_trust).insert(key, learned.clone());
        }
        learned
    }

    /// `searchHookFor`: the turn's hook, or none; a turn that refuses calls or is fenced runs only
    /// with its hook.
    async fn search_hook_for(
        &self,
        context: &TurnContext,
        opts: &Map<String, Value>,
    ) -> Result<Option<(Arc<Hook>, HookDelivery)>, Thrown> {
        let refusals = refuse_except(opts);
        let fence = opts.get("fence").filter(|v| !v.is_null()).cloned();
        let refusing = refusals.is_some() || fence.is_some();
        let repository = opts.get("repositoryMcp").filter(|r| r.is_object());
        let attempt: Result<Option<(Arc<Hook>, HookDelivery)>, String> = async {
            let Some(cwd) = text(opts, "cwd") else {
                if refusing {
                    return Err("the turn names no directory to run in".to_string());
                }
                return Ok(None);
            };
            let nudging = self.search_nudge
                && repository.is_some_and(|r| {
                    r.get("answers").is_some_and(|a| !a.is_null())
                        && r.get("knows").and_then(Value::as_bool) == Some(true)
                });
            let request = HookRequest {
                turn: context.turn.clone(),
                nudging,
                repository: repository
                    .and_then(|r| r.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                cwd: cwd.to_string(),
                refuse_except: refusals.clone(),
                fence: fence.clone(),
            };
            let Some(opened) =
                hook::open(request, self.hook_command.as_deref(), &self.link).await?
            else {
                if refusing {
                    return Err("EO has no hook command to run on this machine".to_string());
                }
                return Ok(None);
            };
            let command = hook::command_line(
                &context.node.exec_path,
                self.hook_command.as_deref().unwrap_or(""),
            );
            let Some(trust) = self
                .trust_for(&command, opened.matcher, &context.node)
                .await
            else {
                opened.close();
                return Err(
                    "the Codex CLI did not report the hook, so it cannot be marked as trusted"
                        .to_string(),
                );
            };
            let delivery = HookDelivery {
                command,
                matcher: opened.matcher.to_string(),
                env: opened.env.clone(),
                trust,
            };
            Ok(Some((Arc::new(opened), delivery)))
        }
        .await;
        match attempt {
            Ok(hook) => Ok(hook),
            Err(why) => {
                if refusals.is_some() {
                    return Err(thrown(format!(
                        "EO could not set up the hook that refuses this turn's other calls, so the turn was not run: {why}"
                    )));
                }
                if fence.is_some() {
                    return Err(thrown(format!(
                        "EO could not set up the hook that fences this turn's pushes, merges and file writes on Codex, so the turn was not run: {why}"
                    )));
                }
                self.link.warn(&format!("[codex] the broad-search hook could not be set up, so this turn runs without it: {why}"));
                Ok(None)
            }
        }
    }

    /// `Date.parse` of a usage limit's reset, which only Node reads as the TypeScript did.
    async fn parsed_stamps(&self, event: &Value) -> HashMap<String, f64> {
        let mut parsed = HashMap::new();
        for stamp in events::stamps_in(event) {
            if let Ok(Value::Number(n)) = self.link.ask("dateParse", json!({ "text": stamp })).await
                && let Some(f) = n.as_f64()
            {
                parsed.insert(stamp, f);
            }
        }
        parsed
    }

    // ─── a start ───

    /// `startedTurn`.
    async fn started_turn(self: &Arc<Self>, co: &mut Co, turn: &Turn) -> Result<bool, Thrown> {
        let opts = &turn.opts;
        if let Some(tools) = opts
            .get("tools")
            .and_then(Value::as_array)
            .filter(|t| !t.is_empty())
            && self.eo_mcp.is_none()
        {
            self.link.warn(&format!("[codex] {} tool(s) requested but no MCP bridge is configured, so they are not available to the agent. Configure the EO MCP service to enable the comment tool.", tools.len()));
        }
        let hook = self.search_hook_for(&turn.context, opts).await?;
        let outcome = async {
            let client = self
                .client_for(
                    &turn.context,
                    opts,
                    hook.as_ref().map(|(_, d)| d),
                    &turn.given.slugs,
                    present(opts, "sandbox"),
                )
                .await?;
            let mut thread = options::thread_options(opts, self.config.as_ref());
            if let Some(instructions) = text(opts, "instructions").filter(|i| !i.is_empty()) {
                thread.insert("baseInstructions".into(), json!(instructions));
            }
            let opening = desktop_agentattachments_rs::port::opening_prompt(
                text(opts, "context").unwrap_or("").to_string(),
                turn.given.section.clone(),
                opts.get("cliTools").cloned().unwrap_or(Value::Null),
            )
            .unwrap_or_default();
            self.stream_turn(
                co,
                Stream {
                    client,
                    resume: None,
                    thread,
                    input: with_attachment_note(&opening, opts.get("attachments")),
                    output_schema: opts.get("outputSchema").filter(|s| !s.is_null()).cloned(),
                    aborted: turn.signal.clone(),
                    live: Arc::clone(&turn.live),
                    hook: hook.as_ref().map(|(h, _)| Arc::clone(h)),
                    stream_deltas: opts.get("streamDeltas").and_then(Value::as_bool) == Some(true),
                    warm_key: text(opts, "warmKey").map(str::to_string),
                    budget_cents: opts.get("budgetCents").and_then(Value::as_f64),
                    facts: None,
                    lost_thrown: false,
                    wind_down: None,
                },
            )
            .await
        }
        .await;
        if let Some((opened, _)) = &hook {
            opened.close();
        }
        outcome
    }

    /// `start`: the skills said first, the turn, and a suggestion after (none, on a start).
    pub fn start(
        self: &Arc<Self>,
        context: TurnContext,
        opts: Map<String, Value>,
        given: Given,
    ) -> Arc<TurnHandle> {
        let live = Arc::new(Live::default());
        let aborted = watch::Sender::new(false);
        let wind_down = watch::Sender::new(false);
        let stop = watch::Sender::new(false);
        let id = context.turn.clone();
        let turn = Turn {
            context,
            opts,
            given: Arc::new(given),
            live: Arc::clone(&live),
            signal: aborted.subscribe(),
        };
        let provider = Arc::clone(self);
        let stop_rx = stop.subscribe();
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            let inner_turn = turn.clone();
            let inner_provider = Arc::clone(&provider);
            let inner = Gen::new(move |mut co| async move {
                if !co.begin().await {
                    return Ok(());
                }
                if !co.give_all(inner_turn.given.offered.clone()).await {
                    return Ok(());
                }
                inner_provider
                    .started_turn(&mut co, &inner_turn)
                    .await
                    .map(|_| ())
            });
            provider
                .suggesting_after(&mut co, &inner, None, &turn, Arc::default(), stop_rx)
                .await
        });
        // A start's interrupt is the turn's alone: it makes no suggestion to stop.
        drop(stop);
        self.handle(generator, live, aborted, None, wind_down, false, &id)
    }

    // ─── resume and fork ───

    /// `resumedThreadOptions`.
    fn resumed_thread_options(&self, opts: &Map<String, Value>) -> Map<String, Value> {
        let mut picked = Map::new();
        for key in ["cwd", "model", "reasoningEffort"] {
            if let Some(v) = opts
                .get(key)
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            {
                picked.insert(key.into(), v.clone());
            }
        }
        if let Some(show) = opts.get("showReasoning").filter(|v| v.is_boolean()) {
            picked.insert("showReasoning".into(), show.clone());
        }
        for key in ["processScope", "sandbox"] {
            if let Some(v) = opts
                .get(key)
                .filter(|v| !v.is_null() && **v != json!(false))
            {
                picked.insert(key.into(), v.clone());
            }
        }
        options::thread_options(&picked, self.config.as_ref())
    }

    /// `resumedTurn`, inside `lostThreadTranslated`.
    #[allow(clippy::too_many_arguments)]
    async fn resumed_turn(
        self: &Arc<Self>,
        co: &mut Co,
        turn: &Turn,
        thread_id: &str,
        message: &str,
        fork: bool,
        facts: Option<SharedFacts>,
        fork_after: Option<u64>,
    ) -> Result<bool, Thrown> {
        let opts = &turn.opts;
        let outcome: Result<bool, Thrown> = async {
            if !co.give_all(turn.given.offered.clone()).await {
                return Ok(false);
            }
            let hook = self.search_hook_for(&turn.context, opts).await?;
            let outcome = async {
                let client = self
                    .client_for(
                        &turn.context,
                        opts,
                        hook.as_ref().map(|(_, d)| d),
                        &turn.given.slugs,
                        present(opts, "sandbox"),
                    )
                    .await?;
                let mut thread = self.resumed_thread_options(opts);
                if fork {
                    thread.insert("fork".into(), json!(true));
                }
                if let Some(after) = fork_after {
                    thread.insert("forkAfterCompletedTurns".into(), json!(after));
                }
                let said = desktop_agentattachments_rs::port::with_skills_section(
                    message.to_string(),
                    turn.given.section.clone(),
                )
                .unwrap_or_default();
                self.stream_turn(
                    co,
                    Stream {
                        client,
                        resume: Some(thread_id.to_string()),
                        thread,
                        input: with_attachment_note(&said, opts.get("attachments")),
                        output_schema: opts.get("outputSchema").filter(|s| !s.is_null()).cloned(),
                        aborted: turn.signal.clone(),
                        live: Arc::clone(&turn.live),
                        hook: hook.as_ref().map(|(h, _)| Arc::clone(h)),
                        stream_deltas: opts.get("streamDeltas").and_then(Value::as_bool)
                            == Some(true),
                        warm_key: text(opts, "warmKey").map(str::to_string),
                        budget_cents: opts.get("budgetCents").and_then(Value::as_f64),
                        facts,
                        lost_thrown: true,
                        wind_down: None,
                    },
                )
                .await
            }
            .await;
            if let Some((opened, _)) = &hook {
                opened.close();
            }
            outcome
        }
        .await;
        // `lostThreadTranslated`.
        outcome.map_err(|error| {
            if error.get("kind").and_then(Value::as_str) != Some("thread_not_found")
                && events::is_missing_session(&message_of(&error))
            {
                json!({ "kind": "thread_not_found", "threadId": thread_id, "provider": PROVIDER })
            } else {
                error
            }
        })
    }

    /// `resume`: a suggestion still being made on this thread stopped, and the turn.
    pub fn resume(
        self: &Arc<Self>,
        context: TurnContext,
        thread_id: String,
        message: String,
        opts: Map<String, Value>,
        given: Given,
    ) -> Arc<TurnHandle> {
        if let Some(earlier) = lock(&self.suggesting).get(&thread_id) {
            earlier.send_replace(true);
        }
        let stop = watch::Sender::new(false);
        if opts.get("suggestNextMessage").and_then(Value::as_bool) == Some(true) {
            lock(&self.suggesting).insert(thread_id.clone(), stop.clone());
        } else {
            lock(&self.suggesting).remove(&thread_id);
        }
        let refusing = refuse_except(&opts).is_some();
        let live = Arc::new(Live::default());
        let aborted = watch::Sender::new(false);
        let wind_down = watch::Sender::new(false);
        let id = context.turn.clone();
        let turn = Turn {
            context,
            opts,
            given: Arc::new(given),
            live: Arc::clone(&live),
            signal: aborted.subscribe(),
        };
        let provider = Arc::clone(self);
        let stop_rx = stop.subscribe();
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            let facts: SharedFacts = Arc::default();
            let inner_turn = turn.clone();
            let inner_provider = Arc::clone(&provider);
            let inner_facts = Arc::clone(&facts);
            let inner_thread = thread_id.clone();
            let inner = Gen::new(move |mut co| async move {
                if !co.begin().await {
                    return Ok(());
                }
                inner_provider
                    .resumed_turn(
                        &mut co,
                        &inner_turn,
                        &inner_thread,
                        &message,
                        false,
                        Some(inner_facts),
                        None,
                    )
                    .await
                    .map(|_| ())
            });
            provider
                .suggesting_after(&mut co, &inner, Some(&thread_id), &turn, facts, stop_rx)
                .await
        });
        self.handle(
            generator,
            live,
            aborted,
            Some(stop),
            wind_down,
            refusing,
            &id,
        )
    }

    /// `forkTurn`'s turn: `lostThreadTranslated` on a fork, behind `refusingCalls`. Node reads it
    /// as `openedFork` does.
    pub fn fork(
        self: &Arc<Self>,
        context: TurnContext,
        thread_id: String,
        message: String,
        opts: Map<String, Value>,
        given: Given,
        fork_after: Option<u64>,
    ) -> Arc<TurnHandle> {
        let refusing = refuse_except(&opts).is_some();
        let live = Arc::new(Live::default());
        let aborted = watch::Sender::new(false);
        let wind_down = watch::Sender::new(false);
        let id = context.turn.clone();
        let turn = Turn {
            context,
            opts,
            given: Arc::new(given),
            live: Arc::clone(&live),
            signal: aborted.subscribe(),
        };
        let provider = Arc::clone(self);
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            provider
                .resumed_turn(&mut co, &turn, &thread_id, &message, true, None, fork_after)
                .await
                .map(|_| ())
        });
        self.handle(generator, live, aborted, None, wind_down, refusing, &id)
    }

    // ─── the suggested next message ───

    fn told(&self, turn: &Turn, outcome: Value) {
        self.link.send(
            json!({ "t": "suggestionOutcome", "turn": turn.context.turn, "outcome": outcome }),
        );
    }

    fn spent(&self, turn: &Turn, spend: Value) {
        self.link
            .send(json!({ "t": "suggestionSpend", "turn": turn.context.turn, "spend": spend }));
    }

    /// `suggestingAfter`.
    async fn suggesting_after(
        self: &Arc<Self>,
        co: &mut Co,
        inner: &Gen,
        thread_id: Option<&str>,
        turn: &Turn,
        facts: SharedFacts,
        stop: watch::Receiver<bool>,
    ) -> Result<(), Thrown> {
        let asked = turn.opts.get("suggestNextMessage").and_then(Value::as_bool) == Some(true);
        let mut answered = false;
        let mut failed = false;
        let mut near_limit = false;
        let mut cancelled = false;
        let reported = AtomicBool::new(false);
        let told = |outcome: Value| {
            if !reported.swap(true, Ordering::SeqCst) {
                self.told(turn, outcome);
            }
        };
        let skipped = |let_go: bool,
                       answered: bool,
                       failed: bool,
                       cancelled: bool,
                       near_limit: bool|
         -> Option<Value> {
            let stopped = let_go || *stop.borrow() || *turn.signal.borrow();
            suggestion_skipped(
                &turn.opts,
                answered,
                failed,
                cancelled,
                near_limit,
                stopped,
                &lock(&facts),
            )
        };
        let outcome: Result<(), Thrown> = async {
            let done = forward(co, inner, |event| {
                match kind(event) {
                    "result" => answered = true,
                    "error" if is_fatal_error(event) => {
                        failed = true;
                        let message = event.get("message").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                        if is_cancellation(&message) {
                            cancelled = true;
                        }
                    }
                    "quota" if at_or_near_limit(event) => near_limit = true,
                    _ => {}
                }
                true
            })
            .await?;
            if !done || !asked {
                return Ok(());
            }
            if let Some(skip) = skipped(false, answered, failed, cancelled, near_limit) {
                told(skip);
                return Ok(());
            }
            let Some(thread_id) = thread_id else {
                told(json!({ "kind": "skipped", "rule": "too_few_turns" }));
                return Ok(());
            };
            // The suggestion's own stop: the turn's signal, its time limit, an interrupt, or a
            // later resume of the thread.
            let (stopping, stopped) = watch::channel(false);
            let timed_out = Arc::new(AtomicBool::new(false));
            let watcher = {
                let stopping = stopping.clone();
                let mut stop = stop.clone();
                let mut signal = turn.signal.clone();
                let timed_out = Arc::clone(&timed_out);
                let limit = self.suggestion_timeout;
                tokio::spawn(async move {
                    tokio::select! {
                        _ = stop.wait_for(|s| *s) => {}
                        _ = signal.wait_for(|s| *s) => {}
                        () = tokio::time::sleep(limit) => { timed_out.store(true, Ordering::SeqCst); }
                    }
                    stopping.send_replace(true);
                })
                .abort_handle()
            };
            let turn_id = lock(&facts).turn_id.clone();
            let outcome = self.suggestion_on(thread_id, turn, turn_id, stopped.clone()).await;
            watcher.abort();
            let stopped_now = *stopped.borrow();
            let by = if timed_out.load(Ordering::SeqCst) { "time_limit" } else { "stopped" };
            match outcome.get("kind").and_then(Value::as_str) {
                Some("stopped") => told(json!({ "kind": "stopped", "by": by })),
                Some("emitted") if stopped_now => told(json!({ "kind": "stopped", "by": by })),
                Some("emitted") => {
                    let text = outcome.get("text").cloned().unwrap_or(Value::Null);
                    told(outcome);
                    if !co.give(json!({ "type": "prompt_suggestion", "text": text, "threadId": thread_id })).await {
                        return Ok(());
                    }
                }
                _ => told(outcome),
            }
            Ok(())
        }
        .await;
        if asked && !reported.load(Ordering::SeqCst) {
            told(
                skipped(true, answered, failed, cancelled, near_limit)
                    .unwrap_or_else(|| json!({ "kind": "skipped", "rule": "aborted" })),
            );
        }
        if let Some(thread_id) = thread_id {
            let mut suggesting = lock(&self.suggesting);
            if suggesting
                .get(thread_id)
                .is_some_and(|s| s.subscribe().same_channel(&stop))
            {
                suggesting.remove(thread_id);
            }
        }
        outcome
    }

    /// `suggestionOn`: a sample of the thread, or a fork of it where it cannot be sampled.
    async fn suggestion_on(
        self: &Arc<Self>,
        thread_id: &str,
        turn: &Turn,
        turn_id: Option<String>,
        stop: watch::Receiver<bool>,
    ) -> Value {
        let fallback = match turn_id {
            None => "The turn's id was not reported, so the thread could not be sampled after it."
                .to_string(),
            Some(turn_id) => match self
                .sampled_suggestion(thread_id, turn, &turn_id, stop.clone())
                .await
            {
                Ok(outcome) => return outcome,
                Err(fallback) => fallback,
            },
        };
        if *stop.borrow() {
            return json!({ "kind": "stopped", "by": "stopped" });
        }
        self.forked_suggestion(thread_id, turn, stop, &fallback)
            .await
    }

    /// `sampledSuggestion`: an outcome, or why the thread could not be sampled.
    async fn sampled_suggestion(
        self: &Arc<Self>,
        thread_id: &str,
        turn: &Turn,
        turn_id: &str,
        stop: watch::Receiver<bool>,
    ) -> Result<Value, String> {
        let started_at = self.now().await;
        let mut opts = turn.opts.clone();
        opts.remove("sandbox");
        let client = match self
            .client_for(&turn.context, &opts, None, &turn.given.slugs, false)
            .await
        {
            Ok(client) => client,
            Err(error) => return Err(message_of(&error)),
        };
        let request = json!({ "expectedTurnId": turn_id, "prompt": suggest::PROMPT, "threadSource": suggest::THREAD_SOURCE, "afterCompletedTurns": suggest::MIN_COMPLETED_TURNS });
        let sample = match client
            .sample(
                thread_id,
                &self.resumed_thread_options(&turn.opts),
                &request,
                stop.clone(),
            )
            .await
        {
            Ok(sample) => sample,
            Err((error, _)) => {
                if *stop.borrow() || error.name == "AbortError" {
                    return Ok(json!({ "kind": "stopped", "by": "stopped" }));
                }
                if error.message.contains(TOO_FEW_COMPLETED_TURNS) {
                    return Ok(json!({ "kind": "skipped", "rule": "too_few_turns" }));
                }
                if error.message.contains(TURNS_NOT_COUNTED) {
                    return Ok(json!({ "kind": "fork_not_opened", "message": error.message }));
                }
                return Err(error.message);
            }
        };
        if let Some(usage) = sample.get("usage").filter(|u| !u.is_null()) {
            let counted = json!({
                "input_tokens": usage.get("inputTokens").cloned().unwrap_or(json!(0)),
                "cached_input_tokens": usage.get("cachedInputTokens").cloned().unwrap_or(json!(0)),
                "cache_write_input_tokens": 0,
                "output_tokens": usage.get("outputTokens").filter(|o| !o.is_null()).cloned().unwrap_or(json!(0)),
                "reasoning_output_tokens": 0,
            });
            let mut event =
                events::usage_event(&counted, sample.get("model").and_then(Value::as_str));
            if let Value::Object(o) = &mut event {
                o.shift_remove("cacheWriteTokens");
            }
            let now = self.now().await;
            self.spent(turn, json!({ "usage": event, "fork": { "mode": "sample" }, "startedAt": events::number(started_at), "durationMs": events::number((now - started_at).max(0.0)), "completed": !*stop.borrow() }));
        }
        if *stop.borrow() {
            return Ok(json!({ "kind": "stopped", "by": "stopped" }));
        }
        match sample.get("text").and_then(Value::as_str) {
            None => Ok(json!({ "kind": "no_suggestion" })),
            Some(text) => Ok(suggest::judged(&suggest::suggestion_in(
                &json!(text),
                turn.opts.get("outputSchema").is_some_and(|s| !s.is_null()),
            ))),
        }
    }

    /// `forkedSuggestion`: the suggestion asked of a fork of the thread.
    async fn forked_suggestion(
        self: &Arc<Self>,
        thread_id: &str,
        turn: &Turn,
        stop: watch::Receiver<bool>,
        sample_refused: &str,
    ) -> Value {
        let started_at = self.now().await;
        let structured = turn.opts.get("outputSchema").is_some_and(|s| !s.is_null());
        // `suggestionForkOptions`: the turn's options less what was its alone, refusing every call.
        let mut opts = turn.opts.clone();
        for own in TURN_ALONE {
            opts.remove(*own);
        }
        opts.insert("refuseCallsExcept".into(), json!([]));
        let given = self.resumed_skills(&opts, true);
        let mut spent: Option<Value> = None;
        let mut fork: Option<Value> = None;
        let mut answer: Option<String> = None;
        let mut failure: Option<String> = None;
        let fork_turn = Turn {
            context: turn.context.clone(),
            opts,
            given: Arc::new(given),
            live: Arc::new(Live::default()),
            signal: stop.clone(),
        };
        let provider = Arc::clone(self);
        let thread = thread_id.to_string();
        let forked = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            provider
                .resumed_turn(
                    &mut co,
                    &fork_turn,
                    &thread,
                    suggest::PROMPT,
                    true,
                    None,
                    Some(suggest::MIN_COMPLETED_TURNS),
                )
                .await
                .map(|_| ())
        });
        // `openedFork`, then the rest of the fork read.
        let mut opened = false;
        let mut read: Vec<Value> = Vec::new();
        let not_opened: Option<Value> = loop {
            match forked.next().await {
                None => {
                    let said = read
                        .iter()
                        .rev()
                        .find(|e| kind(e) == "error")
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let message = said.unwrap_or_else(|| {
                        format!(
                            "The fork of thread \"{thread_id}\" ended before the backend opened it."
                        )
                    });
                    break Some(json!({ "message": message }));
                }
                Some(Err(error)) => {
                    let message =
                        if error.get("kind").and_then(Value::as_str) == Some("thread_not_found") {
                            message_of(&error)
                        } else {
                            format!(
                                "Thread \"{thread_id}\" could not be forked: {}",
                                message_of(&error)
                            )
                        };
                    break Some(json!({ "message": message }));
                }
                Some(Ok(event)) => {
                    let started = kind(&event) == "thread_started";
                    read.push(event);
                    if started {
                        opened = true;
                        break None;
                    }
                }
            }
        };
        if let Some(not) = not_opened {
            let message = not["message"].as_str().unwrap_or("").to_string();
            if message.contains(TOO_FEW_COMPLETED_TURNS) {
                return json!({ "kind": "skipped", "rule": "too_few_turns" });
            }
            return if *stop.borrow() {
                json!({ "kind": "stopped", "by": "stopped" })
            } else {
                json!({ "kind": "fork_not_opened", "message": message })
            };
        }
        let _ = opened;
        let mut take = |event: &Value| match kind(event) {
            "thread_started" => {
                if let Some(f) = event.get("fork").filter(|f| !f.is_null()) {
                    fork = Some(f.clone());
                }
            }
            "usage" => spent = Some(event.clone()),
            "result" => {
                answer = Some(suggest::suggestion_in(
                    event.get("data").unwrap_or(&Value::Null),
                    structured,
                ))
            }
            "error" if is_fatal_error(event) && failure.is_none() => {
                failure = Some(
                    event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                );
            }
            _ => {}
        };
        for event in &read {
            take(event);
        }
        loop {
            match forked.next().await {
                None => break,
                Some(Err(error)) => {
                    failure = Some(message_of(&error));
                    break;
                }
                Some(Ok(event)) => {
                    // `refusingCalls`: the refused calls' effects never reach the reader.
                    if matches!(kind(&event), "skill_loaded" | "file_edit") {
                        continue;
                    }
                    take(&event);
                }
            }
        }
        if let Some(usage) = spent {
            let copied = fork.map(|f| {
                let reason = match f.get("fallbackReason").and_then(Value::as_str).filter(|r| !r.is_empty()) {
                    Some(reason) => format!("{sample_refused}; {reason}"),
                    None => sample_refused.to_string(),
                };
                json!({ "mode": f.get("mode").cloned().unwrap_or(Value::Null), "fallbackReason": reason })
            });
            let now = self.now().await;
            let mut spend = json!({ "usage": usage });
            if let Some(copied) = copied {
                spend["fork"] = copied;
            }
            spend["startedAt"] = events::number(started_at);
            spend["durationMs"] = events::number((now - started_at).max(0.0));
            spend["completed"] = json!(failure.is_none() && !*stop.borrow() && answer.is_some());
            self.spent(turn, spend);
        }
        if *stop.borrow() {
            return json!({ "kind": "stopped", "by": "stopped" });
        }
        if let Some(message) = failure {
            return json!({ "kind": "fork_failed", "message": message });
        }
        match answer {
            None => {
                json!({ "kind": "fork_failed", "message": "The fork's turn ended without an answer." })
            }
            Some(answer) => suggest::judged(&answer),
        }
    }

    /// `resumedSkills`, in the host: a fork's skills written where it runs, and its section
    /// dropped where it may not read them.
    fn resumed_skills(&self, opts: &Map<String, Value>, forking: bool) -> Given {
        let given = skills::for_resume(
            text(opts, "cwd"),
            &self.attached_skills,
            opts.get("skillScope").filter(|s| !s.is_null()),
            opts.get("skillsBefore")
                .and_then(Value::as_array)
                .map(Vec::as_slice),
        );
        if let Some(warning) = &given.warning {
            self.link.warn(warning);
        }
        let mut given = given;
        if forking
            && let Some(except) = refuse_except(opts)
            && !except.iter().any(|t| t == events::SKILL_READ_TOOL)
        {
            given.section = String::new();
        }
        given
    }

    // ─── prewarm, side calls, describe ───

    /// `prewarm`: the turn's app-server started ahead of it, with what Node reads now.
    pub fn prewarm(self: &Arc<Self>, context: TurnContext, turn: Map<String, Value>) {
        if present(&turn, "repositoryMcp") || present(&turn, "fence") || present(&turn, "sandbox") {
            return;
        }
        let start = text(&turn, "kind") == Some("start");
        let mut thread = if start {
            options::thread_options(&turn, self.config.as_ref())
        } else {
            self.resumed_thread_options(&turn)
        };
        if start && let Some(instructions) = text(&turn, "instructions").filter(|i| !i.is_empty()) {
            thread.insert("baseInstructions".into(), json!(instructions));
        }
        let slugs: Vec<String> = if text(&turn, "cwd").is_none() {
            Vec::new()
        } else {
            skills::deliverable_skills(&skills::skills_for_run(
                &self.attached_skills,
                turn.get("skillScope").filter(|s| !s.is_null()),
            ))
            .iter()
            .filter_map(|s| s.get("slug").and_then(Value::as_str).map(str::to_string))
            .collect()
        };
        SETTING_UP.fetch_add(1, Ordering::SeqCst);
        let provider = Arc::clone(self);
        tokio::spawn(async move {
            let mut opts = turn.clone();
            opts.remove("repositoryMcp");
            opts.remove("sandbox");
            match provider
                .client_for(&context, &opts, None, &slugs, false)
                .await
            {
                Ok(client) => client.prewarm(
                    if start {
                        None
                    } else {
                        text(&turn, "threadId").map(str::to_string)
                    },
                    thread,
                    text(&turn, "warmKey").map(str::to_string),
                ),
                Err(error) => provider.link.warn(&format!(
                    "[eo] could not start Codex ahead of a turn: Error: {}",
                    message_of(&error)
                )),
            }
            SETTING_UP.fetch_sub(1, Ordering::SeqCst);
            SET_UP.notify_waiters();
        });
    }

    /// `sideCall`.
    pub fn side_call(
        self: &Arc<Self>,
        context: TurnContext,
        opts: Map<String, Value>,
    ) -> Arc<TurnHandle> {
        let live = Arc::new(Live::default());
        let aborted = watch::Sender::new(false);
        let wind_down = watch::Sender::new(false);
        let signal = aborted.subscribe();
        let winding = wind_down.subscribe();
        let id = context.turn.clone();
        let provider = Arc::clone(self);
        let body_live = Arc::clone(&live);
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            let person = Person::of(&context.node);
            let home = match &provider.home {
                HomeSource::Inherited => Ok(None),
                HomeSource::Node => provider
                    .link
                    .ask("codexHome", json!({ "provider": provider.id }))
                    .await
                    .map(|h| h.as_str().map(str::to_string)),
                HomeSource::Agent { roots, agent } => {
                    match home::choose(roots, agent, None, &person).await {
                        Choice::Own { path, .. } => Ok(Some(path)),
                        Choice::Person { .. } => Ok(None),
                        Choice::Unavailable { problem } | Choice::Thrown { message: problem } => {
                            Err(problem)
                        }
                    }
                }
                HomeSource::SideCalls { roots } => {
                    home::side_call_home(roots, &person).await.map(Some)
                }
            };
            let home = match home {
                Err(message) => {
                    co.give(json!({ "type": "error", "message": message, "retryable": false }))
                        .await;
                    return Ok(());
                }
                Ok(None) => {
                    co.give(json!({ "type": "error", "message": "A Codex side call runs only in a Codex home of its own, and none was given, so the call was not made: in the person's own home it would start their MCP servers and read their settings.", "retryable": false })).await;
                    return Ok(());
                }
                Ok(Some(home)) => home,
            };
            let model = text(&opts, "model").map(str::to_string);
            let caches: Vec<String> = if provider.caches_from_node {
                provider
                    .link
                    .ask(
                        "codexModelCaches",
                        json!({ "provider": provider.id, "home": home }),
                    )
                    .await
                    .ok()
                    .and_then(|v| {
                        v.as_array().map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                    })
                    .unwrap_or_default()
            } else {
                vec![crate::paths::join(&[&home, "models_cache.json"])]
            };
            let tmp = super::lockdown::node_tmpdir(&context.node.env);
            let mut written = super::lockdown::write_catalog(model.as_deref(), &caches, None, &tmp)
                .map_err(thrown)?;
            if matches!(written, super::lockdown::Written::Unlisted(_)) {
                let listing: Option<String> = if provider.listing_from_node {
                    provider
                        .link
                        .ask(
                            "codexListModels",
                            json!({ "provider": provider.id, "turn": context.turn, "home": home }),
                        )
                        .await
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                } else {
                    super::models::list_in_side_call_home(
                        provider.executable.as_deref(),
                        &home,
                        &context.node,
                        &provider.link,
                        signal.clone(),
                    )
                    .await
                };
                written = super::lockdown::write_catalog(
                    model.as_deref(),
                    &caches,
                    listing.as_deref(),
                    &tmp,
                )
                .map_err(thrown)?;
            }
            let catalog = match written {
                super::lockdown::Written::Ok(catalog) => catalog,
                super::lockdown::Written::NoModel(problem)
                | super::lockdown::Written::Unlisted(problem) => {
                    co.give(json!({ "type": "error", "message": problem, "retryable": false }))
                        .await;
                    return Ok(());
                }
            };
            provider.link.send(json!({ "t": "codexSideCallCatalog", "provider": provider.id, "turn": context.turn, "path": catalog.path }));
            let mut built = options::side_call_options(
                provider.executable.as_deref(),
                &home,
                &catalog.path,
                &context.node,
            );
            provider.finish_options(&mut built, &context);
            let client = Client::new(built, Arc::clone(&provider.link));
            let outcome = provider
                .stream_turn(
                    &mut co,
                    Stream {
                        client,
                        resume: None,
                        thread: options::side_call_thread_options(&opts),
                        input: text(&opts, "input").unwrap_or("").to_string(),
                        output_schema: opts.get("outputSchema").filter(|s| !s.is_null()).cloned(),
                        aborted: signal,
                        live: body_live,
                        hook: None,
                        stream_deltas: true,
                        warm_key: None,
                        budget_cents: opts.get("budgetCents").and_then(Value::as_f64),
                        facts: None,
                        lost_thrown: false,
                        wind_down: Some(winding),
                    },
                )
                .await;
            catalog.remove();
            outcome.map(|_| ())
        });
        self.handle(generator, live, aborted, None, wind_down, false, &id)
    }

    /// `describeSession`.
    pub fn describe(&self, turn: &Map<String, Value>, has_admin: bool) -> Value {
        let thread = options::thread_options(turn, self.config.as_ref());
        let slugs: Vec<Value> = skills::deliverable_skills(&skills::skills_for_run(
            &self.attached_skills,
            turn.get("skillScope").filter(|s| !s.is_null()),
        ))
        .iter()
        .map(|s| s.get("slug").cloned().unwrap_or(Value::Null))
        .collect();
        json!({
            "instructionsSlot": "baseInstructions",
            "model": thread.get("model").cloned().unwrap_or(Value::Null),
            "reasoningEffort": thread.get("modelReasoningEffort").cloned().unwrap_or(Value::Null),
            "policy": [
                { "name": "sandboxMode", "value": crate::text::js_string(thread.get("sandboxMode").unwrap_or(&Value::Null)) },
                { "name": "approvalPolicy", "value": crate::text::js_string(thread.get("approvalPolicy").unwrap_or(&Value::Null)) },
            ],
            "mcpServers": options::server_names(&self.adapter(), turn.get("repositoryMcp").filter(|r| r.is_object()), has_admin),
            "allowedTools": null,
            "skills": slugs,
            "inheritsAmbientConfig": self.inherits_ambient(),
        })
    }
}

/// `/\binterrupted\b|\bcancell?ed\b/i`, on a lowercased message.
fn is_cancellation(message: &str) -> bool {
    let word = |w: &str| {
        message.match_indices(w).any(|(at, _)| {
            let before = message[..at].chars().last();
            let after = message[at + w.len()..].chars().next();
            let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            edge(before) && edge(after)
        })
    };
    word("interrupted") || word("cancelled") || word("canceled")
}

/// `atOrNearLimit`.
fn at_or_near_limit(reading: &Value) -> bool {
    reading.get("status").and_then(Value::as_str) != Some("allowed")
        || reading
            .get("utilization")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= suggest::NEAR_LIMIT_PERCENT
}

/// `suggestionSkipped`.
fn suggestion_skipped(
    opts: &Map<String, Value>,
    answered: bool,
    failed: bool,
    cancelled: bool,
    near_limit: bool,
    stopped: bool,
    facts: &Facts,
) -> Option<Value> {
    if refuse_except(opts).is_some() {
        return Some(json!({ "kind": "skipped", "rule": "refused_calls" }));
    }
    if cancelled {
        return Some(json!({ "kind": "skipped", "rule": "cancelled" }));
    }
    if failed {
        return Some(json!({ "kind": "skipped", "rule": "failed" }));
    }
    if !answered {
        return Some(json!({ "kind": "skipped", "rule": "no_result" }));
    }
    if stopped {
        return Some(json!({ "kind": "skipped", "rule": "aborted" }));
    }
    if near_limit {
        return Some(json!({ "kind": "skipped", "rule": "near_limit" }));
    }
    if let Some(last) = &facts.last_request {
        let field = |k: &str| last.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let uncached = (field("input_tokens") - field("cached_input_tokens")).max(0.0)
            + field("output_tokens");
        let cached = field("cached_input_tokens");
        if suggest::mostly_uncached(uncached, cached) {
            return Some(
                json!({ "kind": "skipped", "rule": "uncached", "uncachedTokens": events::number(uncached), "cachedTokens": events::number(cached) }),
            );
        }
    }
    None
}
