//! A `tools/call`, run by the core (rust/W8.md M1b): `server.ts`'s `answerToolCall` and
//! `callTool`, the host's layers under every tool (`narrow.ts`'s split and cut, `itemKeys.ts`'s
//! keys, `legacyNames.ts`' spelling, `dispatchAs`' stamps), the administrative host's
//! `refuseCall`/`observeCall`, `aliasUse.ts`'s note of which name a client called ([`super::alias_use`]), and the runs of
//! the tools in [`native`]: `catalog.ts`'s `channelTool`s whose arguments reach their channel as
//! the client sent them, and `eo_guide`.
//!
//! What a tool answers with is `render.ts`'s, which `rust/desktop-mcphost-rs` ports and gates
//! (`port::render_*`): a tool here hands its channel's answer to the same renderer the TypeScript
//! does, so the words are the port's and M1c is left only the tools that are not here. Every other
//! tool is still the backend's (`ask mcpTool`, `mcpHost/remote.ts`): one whose arguments go through
//! a zod schema of its own (`ChannelToolSpec.input`), a hand-written run, or one whose channel the
//! host stamps (`withActingAgent`, `withPathsFrom`, `withMcpClient`) and the core does not answer:
//! a stamped call handed to the backend as a window's would lose its stamps there, and an agent's
//! press would be recorded as the person's (invariant 11).
//!
//! A tool's arguments are the client's, renamed: a tool that advertises a renamed key (`ticketId`)
//! has the old spelling turned into EO's own (`boundaryArguments`) and the call handed to the
//! channel, whose own check is the schema the TypeScript's tool parses with. So the channel's
//! refusal of a payload is the tool's, reworded as the tool words it (`Invalid arguments for
//! "item_get".`); what the channel is handed differs from the TypeScript's only in what that
//! parse would have dropped or reordered before the channel parsed it again.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use desktop_mcphost_rs::port;
use eo_js::{Js, is_js_whitespace};
use serde_json::{Map, Value, json};

use super::catalog::{Audience, Tool, catalog};

/// A future on the core's actor.
pub type Pending<T> = Pin<Box<dyn Future<Output = T>>>;

/// `items:resolveKey`, the channel a key is resolved through (`RESOLVE_KEY_CHANNEL`).
const RESOLVE_KEY_CHANNEL: &str = "items:resolveKey";

/// `ITEM_ID_ARGUMENTS`.
const ITEM_ID_ARGUMENTS: [&str; 2] = ["itemId", "ticketId"];

/// `legacyNames.ts`' `TO_LEGACY`: EO's word, and the spelling the boundary has always used.
const TO_LEGACY: [(&str, &str); 10] = [
    ("item", "ticket"),
    ("items", "tickets"),
    ("itemId", "ticketId"),
    ("itemKey", "ticketKey"),
    ("itemState", "ticketState"),
    ("itemTitle", "ticketTitle"),
    ("itemTypeLabel", "ticketTypeLabel"),
    ("itemCount", "ticketCount"),
    ("perItemAttemptLimit", "perTicketAttemptLimit"),
    ("perItemBudgetCents", "perTicketBudgetCents"),
];

/// `ACTING_DEVICE_KEY`: taken off every actor-scoped call (EO-326).
const ACTING_DEVICE_KEY: &str = "actingDeviceId";

/// `ACTOR_SCOPED_CHANNELS` (`packages/core/src/ipc.ts`).
const ACTOR_SCOPED_CHANNELS: [&str; 27] = [
    "people:me",
    "policy:get",
    "policy:save",
    "policy:setSecret",
    "policy:clearSecret",
    "work:submitItem",
    "projects:list",
    "items:list",
    "items:listArchived",
    "inbox:list",
    "messages:answer",
    "messages:dismiss",
    "mentions:open",
    "items:move",
    "items:moveToVersion",
    "items:decide",
    "items:claim",
    "items:assign",
    "items:takeOver",
    "items:update",
    "items:addAttachments",
    "items:removeAttachment",
    "attachments:delete",
    "items:authority",
    "comments:post",
    "sections:publish",
    "suggestions:create",
];

/// `AGENT_ACTED_CHANNELS`: where the administrative host stamps the system agent asking.
const AGENT_ACTED_CHANNELS: [&str; 8] = [
    "items:decide",
    "comments:post",
    "skills:save",
    "skills:setEnabled",
    "skills:archive",
    "skills:restoreVersion",
    "messages:answer",
    "messages:dismiss",
];

/// `MCP_CLIENT_MARKED_CHANNELS`: where the external host says an outside client is pressing.
const MCP_CLIENT_MARKED_CHANNELS: [&str; 2] = ["messages:answer", "messages:dismiss"];

/// `PATHS_CHANNELS`: where a host stamps where files may be named from (EO-700).
const PATHS_CHANNELS: [&str; 4] = [
    "comments:post",
    "work:submitItem",
    "work:submitPlan",
    "items:update",
];

/// Whether a host may stamp something on a call to `channel`, whoever is asking.
pub fn stamped_channel(channel: &str) -> bool {
    AGENT_ACTED_CHANNELS.contains(&channel)
        || MCP_CLIENT_MARKED_CHANNELS.contains(&channel)
        || PATHS_CHANNELS.contains(&channel)
}

// ── The call ─────────────────────────────────────────────────────────

/// One `tools/call`, as the host hands it on (`ask mcpTool`'s arguments, `remote.ts`' `ToolAsk`).
#[derive(Debug, Clone)]
pub struct Call {
    pub audience: Audience,
    /// What the client called itself at initialize.
    pub client: Option<String>,
    pub name: String,
    pub arguments: Option<Value>,
    pub dangerous_operations: bool,
    /// The system agent the turn holding the credential is (EO-585).
    pub acting_agent: Option<String>,
    /// Where this caller may name files from (EO-700).
    pub paths_from: Value,
}

impl Call {
    /// `isToolAsk`, read.
    pub fn from_ask(ask: &Value) -> Option<Self> {
        let audience = match ask.get("audience").and_then(Value::as_str)? {
            "admin" => Audience::Admin,
            "external" => Audience::External,
            _ => return None,
        };
        Some(Self {
            audience,
            client: ask.get("client").and_then(Value::as_str).map(str::to_owned),
            name: ask.get("name").and_then(Value::as_str)?.to_owned(),
            arguments: ask.get("arguments").cloned(),
            dangerous_operations: ask.get("dangerousOperations") == Some(&Value::Bool(true)),
            acting_agent: ask
                .get("actingAgentId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            paths_from: ask
                .get("pathsFrom")
                .cloned()
                .unwrap_or_else(|| default_paths_from(audience)),
        })
    }
}

/// `defaultPathsFrom(audience)`.
pub fn default_paths_from(audience: Audience) -> Value {
    match audience {
        Audience::External => json!({ "kind": "anywhere" }),
        Audience::Admin => json!({ "kind": "directory", "directory": null }),
    }
}

/// What the core reaches while it runs a tool.
pub trait Host {
    /// One channel, through the router or the backend: its `IpcResult`.
    fn dispatch(&self, channel: &str, payload: Option<Value>) -> Pending<Value>;
    /// The administrative host's `refuseCall`, asked by EO's own name for the tool. An `Err` is
    /// what it threw, which fails the call as the TypeScript's throw does.
    fn refuse(&self, tool: &str, args: &Value) -> Result<Option<String>, String>;
    /// The administrative host's `observeCall`, told of a call that ran. Never fails the call.
    fn observe(&self, tool: &str, args: &Value, data: &Value);
    /// `recordToolCall(db, client, tool)`. Never fails the call.
    fn record(&self, client: &str, tool: &str);
}

// ── Which tools are run here ─────────────────────────────────────────

/// How a tool's answer is put into words (`ChannelToolSpec.render`), given the answer and what
/// the channel was asked.
pub type Render = fn(&Value, &Value) -> Result<Value, String>;
/// A refusal that arrived on a successful call (`ChannelToolSpec.refusal`), given EO's own name
/// for the tool.
pub type Refusal = fn(&Value, &str) -> Result<Option<String>, String>;
/// What of the answer an agent is given as structured data (`ChannelToolSpec.forAgent`).
pub type ForAgent = fn(&Value) -> Result<Value, String>;
/// A tool's own schema (`ChannelToolSpec.input`): what it dispatches, or zod's issues.
pub type Check = fn(&Value) -> Result<Value, Vec<String>>;

/// What a `channelTool` takes (`ChannelToolSpec.input`).
pub enum Input {
    /// What its channel takes: the client's arguments, renamed, handed to the channel, whose own
    /// check is the schema the TypeScript's tool parses with.
    Channel,
    /// Its channel's schema less these keys (`.omit(...)`): the keys taken off and the rest
    /// handed to the channel, whose check is the rest of the schema.
    Without(&'static [&'static str]),
    /// A schema of its own, checked here.
    Parsed(Check),
}

/// A `channelTool` run here: its channel, what it takes, its renderer, its refusal and what an
/// agent is given.
pub struct Spec {
    pub channel: &'static str,
    pub render: Render,
    pub refusal: Option<Refusal>,
    pub input: Input,
    pub for_agent: Option<ForAgent>,
}

impl Spec {
    pub fn new(channel: &'static str, render: Render, refusal: Option<Refusal>) -> Self {
        Self {
            channel,
            render,
            refusal,
            input: Input::Channel,
            for_agent: None,
        }
    }

    #[must_use]
    pub fn input(mut self, input: Input) -> Self {
        self.input = input;
        self
    }

    #[must_use]
    pub fn for_agent(mut self, for_agent: ForAgent) -> Self {
        self.for_agent = Some(for_agent);
        self
    }
}

/// A hand-written `run` (or `runWhole`): the dispatch below the tool, its arguments once the
/// host has resolved them, and the listener the call arrived on.
pub type HandRun = fn(Rc<Stamping>, Value, Audience) -> Pending<Result<Outcome, String>>;

/// A tool built by hand rather than over one channel.
pub struct Hand {
    pub run: HandRun,
    /// `runWhole`: the answer to narrow, for a tool whose channel pages its own list.
    pub whole: Option<HandRun>,
}

/// How the core runs one tool.
pub enum Run {
    Channel(Spec),
    Hand(Hand),
}

/// EO's own name for a tool (`canonicalToolName`).
pub fn canonical(name: &str) -> String {
    port::deprecations::canonical_tool_name(name.to_owned()).unwrap_or_else(|_| name.to_owned())
}

/// `toolNamed(name, audience)`: the tool a client named, if this listener offers it.
fn tool_named(name: &str, audience: Audience) -> Option<&'static Tool> {
    catalog().named(name).filter(|tool| tool.offered(audience))
}

/// Whether the core answers this call itself: a name this listener does not offer, `eo_guide`,
/// and every tool [`super::runs::of`] runs (rust/W8.md M1c: all of them). A channel a tool reaches
/// is the router's or the backend's ([`OnTheCore`]), stamps and all.
pub fn answered_here(call: &Call) -> bool {
    let Some(tool) = tool_named(&call.name, call.audience) else {
        return true;
    };
    let canonical = canonical(&tool.name);
    canonical == "eo_guide" || super::runs::of(&canonical).is_some()
}

// ── The run ──────────────────────────────────────────────────────────

/// What a tool answers before `callTool` puts it on the wire (`ToolOutcome`).
pub enum Outcome {
    Answered {
        text: Value,
        data: Value,
        refused: bool,
    },
    Failed {
        message: String,
        issues: Vec<String>,
    },
}

/// `{isError: true, content: [{type: "text", text}]}`, as `CallToolResultSchema` hands it on.
fn error_result(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": true })
}

/// A success, as `CallToolResultSchema` hands it on: content, structuredContent, isError.
fn result(text: Value, structured: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": structured, "isError": false })
}

fn is_plain_object(value: &Value) -> bool {
    value.is_object()
}

/// `String(value)`, for a sentence that should have been one.
fn words(value: &Value) -> String {
    Js::of(value).to_js_string()
}

/// The answer to one `tools/call`, whole (`remoteToolAnswer` then `answerToolCall`), for a call
/// [`answered_here`] says is the core's.
pub async fn answer(call: Call, host: Rc<dyn Host>) -> Result<Value, String> {
    // `server.ts`'s handler: written down first, never failing the call (KAN-178).
    if call.audience == Audience::External
        && let Some(client) = &call.client
    {
        host.record(client, &call.name);
    }
    let Some(tool) = tool_named(&call.name, call.audience) else {
        return Ok(error_result(format!(
            "EO has no tool named \"{}\".",
            call.name
        )));
    };
    let canonical = canonical(&tool.name);
    let args = call.arguments.clone().unwrap_or_else(|| json!({}));
    let admin = call.audience == Audience::Admin;
    // By EO's own name, so a rule about one tool cannot be walked round through an alias of it.
    if admin && let Some(refused) = host.refuse(&canonical, &args)? {
        return Ok(error_result(refused));
    }
    // Re-checked here and not only in tools/list: a client can call a tool it was never shown.
    if !tool.allowed(call.dangerous_operations) {
        return Ok(error_result(gate_refusal(&canonical)));
    }

    // The narrowing parameters are the host's, taken off before the tool sees the call.
    let keys = if tool.read {
        port::narrowing_keys_for(tool.list.clone())?
    } else {
        Vec::new()
    };
    let split = port::split_arguments(args.clone(), Value::Array(keys))?;
    if split["ok"] != Value::Bool(true) {
        let issues: Vec<String> = split["issues"]
            .as_array()
            .map(|issues| issues.iter().map(words).collect())
            .unwrap_or_default();
        return Ok(error_result(format!(
            "Invalid arguments for \"{canonical}\". Nothing was read.\n{}",
            bullets(&issues)
        )));
    }
    let narrowing = split["narrowing"].clone();
    let rest = split["rest"].clone();

    let dispatch = Rc::new(Stamping {
        host: Rc::clone(&host),
        audience: call.audience,
        acting_agent: call.acting_agent.clone(),
        paths_from: call.paths_from.clone(),
    });

    // An item's key where its id is asked for, turned into the id before the tool runs.
    let item_keys = port::item_id_arguments_of(tool.listed["inputSchema"].clone())?;
    let names: &[&str] = if item_keys.is_empty() {
        &[]
    } else {
        &ITEM_ID_ARGUMENTS
    };
    let resolved = match resolve_item_keys(&dispatch, rest, names).await? {
        Ok(resolved) => resolved,
        Err(message) => {
            let nothing = if tool.read {
                "Nothing was read."
            } else {
                "Nothing was changed."
            };
            return Ok(error_result(format!("{message} {nothing}")));
        }
    };

    let ran = if canonical == "eo_guide" {
        None
    } else {
        let Some(ran) = super::runs::of(&canonical) else {
            return Err(format!("{} is not run by the core", tool.name));
        };
        Some(ran)
    };
    let outcome = match &ran {
        None => guide(&resolved),
        Some(Run::Channel(spec)) => {
            run(spec, tool, &canonical, resolved.clone(), &dispatch).await?
        }
        // Narrowed over the whole list where a tool's channel pages its own (`runWhole`).
        Some(Run::Hand(hand)) => {
            let run = match hand.whole {
                Some(whole) if !narrowing.is_null() => whole,
                _ => hand.run,
            };
            run(Rc::clone(&dispatch), resolved.clone(), call.audience).await?
        }
    };
    let (text, data, refused) = match outcome {
        Outcome::Answered {
            text,
            data,
            refused,
        } => (text, data, refused),
        Outcome::Failed { message, issues } => {
            return Ok(error_result(format!("{message}{}", detail(&issues))));
        }
    };

    if admin {
        host.observe(&canonical, &args, &data);
    }

    let shaped = port::to_legacy_shape(data)?;
    if tool.read && !refused && is_plain_object(&shaped) {
        if !narrowing.is_null() {
            let answer = port::narrow_answer(shaped.clone(), tool.list.clone(), narrowing)?;
            return Ok(result(answer["text"].clone(), answer["data"].clone()));
        }
        let cut = match &text {
            Value::String(text) => port::within_budget(
                text.clone(),
                shaped.clone(),
                tool.list.clone(),
                canonical.clone(),
            )?,
            _ => None,
        };
        if let Some(cut) = cut {
            // An answer over the budget from a tool whose channel pages its own list is cut from
            // the whole list, read again (`narrowedAnswer`).
            let whole = match &ran {
                Some(Run::Hand(Hand {
                    whole: Some(whole), ..
                })) => whole(Rc::clone(&dispatch), resolved, call.audience).await?,
                _ => return Ok(result(cut["text"].clone(), cut["data"].clone())),
            };
            let (whole_text, whole_data, whole_refused) = match whole {
                Outcome::Failed { message, issues } => {
                    return Ok(error_result(format!("{message}{}", detail(&issues))));
                }
                Outcome::Answered {
                    text,
                    data,
                    refused,
                } => (text, data, refused),
            };
            let whole_shaped = port::to_legacy_shape(whole_data)?;
            if whole_refused || !is_plain_object(&whole_shaped) {
                return Ok(result(cut["text"].clone(), cut["data"].clone()));
            }
            let recut = match &whole_text {
                Value::String(text) => port::within_budget(
                    text.clone(),
                    whole_shaped.clone(),
                    tool.list.clone(),
                    canonical.clone(),
                )?,
                _ => None,
            };
            return Ok(match recut {
                Some(answer) => result(answer["text"].clone(), answer["data"].clone()),
                None => result(whole_text, whole_shaped),
            });
        }
    }
    let structured = if is_plain_object(&shaped) {
        shaped
    } else {
        json!({ "result": shaped })
    };
    Ok(result(text, structured))
}

/// The issues under a failure's message, or nothing.
fn detail(issues: &[String]) -> String {
    if issues.is_empty() {
        String::new()
    } else {
        format!("\n{}", bullets(issues))
    }
}

/// `- issue` lines.
fn bullets(issues: &[String]) -> String {
    issues
        .iter()
        .map(|issue| format!("- {issue}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `gateRefusal(toolName)`.
pub fn gate_refusal(tool: &str) -> String {
    format!(
        "`{tool}` is a destructive tool. EO keeps those off until someone turns on \"Allow destructive operations\" in Settings → MCP server, on the machine EO is running on. Nothing has been changed. Do not try another tool to achieve the same thing."
    )
}

/// `eo_guide`'s run.
fn guide(args: &Value) -> Outcome {
    let guides = &catalog().guides;
    let Some(name) = args.get("name").and_then(Value::as_str) else {
        let mut lines = vec![
            "EO's guides — call eo_guide again with one of these names:".to_owned(),
            String::new(),
        ];
        lines.extend(
            guides
                .iter()
                .map(|guide| format!("- `{}` — {}", guide.name, guide.description)),
        );
        let listed: Vec<Value> = guides
            .iter()
            .map(|guide| json!({ "name": guide.name, "title": guide.title, "description": guide.description }))
            .collect();
        return Outcome::Answered {
            text: Value::String(lines.join("\n")),
            data: json!({ "guides": listed }),
            refused: false,
        };
    };
    match guides.iter().find(|guide| guide.name == name) {
        None => Outcome::Failed {
            message: format!(
                "EO has no guide named \"{name}\". Call eo_guide with no arguments to see what exists."
            ),
            issues: Vec::new(),
        },
        Some(guide) => Outcome::Answered {
            text: Value::String(guide.body.clone()),
            data: json!({ "name": guide.name, "title": guide.title, "body": guide.body }),
            refused: false,
        },
    }
}

/// The renamed keys a tool advertises, as `[EO's word, the old spelling]` in its schema's order:
/// `renamedTopLevel` of the schema `boundaryArguments` was built from, read back off the schema
/// it advertises in either spelling.
fn renamed_pairs(tool: &Tool) -> Vec<(&'static str, &'static str)> {
    let Some(properties) = tool.listed["inputSchema"]["properties"].as_object() else {
        return Vec::new();
    };
    properties
        .keys()
        .filter_map(|key| {
            TO_LEGACY
                .iter()
                .find(|(current, legacy)| key == current || key == legacy)
                .copied()
        })
        .collect()
}

/// `spelledTool`'s `run`, for a [`Run::Channel`] tool: its renamed arguments in EO's spelling.
async fn run(
    spec: &Spec,
    tool: &Tool,
    canonical: &str,
    args: Value,
    dispatch: &Stamping,
) -> Result<Outcome, String> {
    let pairs = renamed_pairs(tool);
    let translated = !pairs.is_empty();
    let mut shaped = args;
    if translated && let Value::Object(given) = &shaped {
        // `boundaryArguments`' refusal of both spellings of one field.
        let issues: Vec<String> = pairs
            .iter()
            .filter(|(current, legacy)| given.contains_key(*current) && given.contains_key(*legacy))
            .map(|(current, legacy)| {
                format!(
                    "Send `{legacy}` or `{current}`, not both — they are two spellings of one field and EO will not guess which you meant. `{legacy}` is the spelling this boundary has always used and `{current}` is EO's own; either is taken."
                )
            })
            .collect();
        if !issues.is_empty() {
            return Ok(Outcome::Failed {
                message: format!("Invalid arguments for \"{canonical}\"."),
                issues,
            });
        }
        let mut out = given.clone();
        for (current, legacy) in &pairs {
            if let Some(value) = out.shift_remove(*legacy) {
                out.insert((*current).to_owned(), value);
            }
        }
        shaped = Value::Object(out);
    }
    match prepare(spec, canonical, shaped, translated)? {
        Ok(prepared) => {
            let answer = dispatch.call(spec.channel, prepared.payload.clone()).await;
            finish(spec, canonical, &answer, prepared)
        }
        Err(outcome) => Ok(outcome),
    }
}

/// A `channelTool`'s `run` over arguments already in EO's spelling, for a tool that wraps one.
pub async fn run_channel(
    spec: &Spec,
    canonical: &str,
    args: Value,
    dispatch: &Stamping,
) -> Result<Outcome, String> {
    match prepare(spec, canonical, args, false)? {
        Ok(prepared) => {
            let answer = dispatch.call(spec.channel, prepared.payload.clone()).await;
            finish(spec, canonical, &answer, prepared)
        }
        Err(outcome) => Ok(outcome),
    }
}

/// What a `channelTool` dispatches, once its own schema has passed it.
pub struct Prepared {
    /// The payload, as the person: the host stamps who is asking below it.
    pub payload: Option<Value>,
    /// Whether the channel's check is the tool's own, so its refusal is reworded as the tool's.
    checked_here: bool,
}

/// The tool's own schema, where it has one (what it parses is what is dispatched), and the
/// payload it sends; or the tool's refusal of its arguments.
pub fn prepare(
    spec: &Spec,
    canonical: &str,
    args: Value,
    translated: bool,
) -> Result<Result<Prepared, Outcome>, String> {
    let mut shaped = args;
    let checked_here = match &spec.input {
        Input::Channel => translated,
        Input::Without(keys) => {
            if let Value::Object(given) = &mut shaped {
                for key in *keys {
                    given.shift_remove(*key);
                }
            }
            true
        }
        Input::Parsed(check) => match check(&shaped) {
            Ok(parsed) => {
                shaped = parsed;
                false
            }
            Err(issues) => {
                return Ok(Err(Outcome::Failed {
                    message: format!("Invalid arguments for \"{canonical}\"."),
                    issues,
                }));
            }
        },
    };

    let void = port::is_void_channel(json!(spec.channel))?;
    let mut payload = if void { None } else { Some(shaped) };
    if ACTOR_SCOPED_CHANNELS.contains(&spec.channel)
        && let Some(Value::Object(fields)) = &mut payload
    {
        fields.shift_remove(ACTING_DEVICE_KEY);
    }
    // Never an agent by its own say-so (EO-585): the host stamps who is asking below this.
    let payload = crate::router::as_the_person(payload);
    Ok(Ok(Prepared {
        payload,
        checked_here,
    }))
}

/// The channel's `IpcResult`, as the tool answers it.
pub fn finish(
    spec: &Spec,
    canonical: &str,
    answer: &Value,
    prepared: Prepared,
) -> Result<Outcome, String> {
    if answer["ok"] != Value::Bool(true) {
        let error = &answer["error"];
        let mut message = words(&error["message"]);
        let issues = error["issues"]
            .as_array()
            .map(|issues| issues.iter().map(words).collect())
            .unwrap_or_default();
        // The channel's check is the schema the TypeScript's tool parses with first, so its
        // refusal of the payload is the tool's.
        if prepared.checked_here
            && message == format!("Invalid request payload for \"{}\"", spec.channel)
        {
            message = format!("Invalid arguments for \"{canonical}\".");
        }
        return Ok(Outcome::Failed { message, issues });
    }
    let data = answer["data"].clone();
    let refusal = match spec.refusal {
        Some(refusal) => refusal(&data, canonical)?,
        None => None,
    };
    let request = prepared.payload.unwrap_or(Value::Null);
    let text = match &refusal {
        Some(refused) => Value::String(refused.clone()),
        None => (spec.render)(&data, &request)?,
    };
    // Shaped for an agent where the tool says so (EO-522), before the host narrows anything.
    let data = match spec.for_agent {
        Some(for_agent) => for_agent(&data)?,
        None => data,
    };
    Ok(Outcome::Answered {
        text,
        data,
        refused: refusal.is_some(),
    })
}

/// `dispatchAs(actingAgentId, pathsFrom, audience, through)`: the host's stamps, below every
/// tool.
pub struct Stamping {
    host: Rc<dyn Host>,
    audience: Audience,
    acting_agent: Option<String>,
    paths_from: Value,
}

impl Stamping {
    /// One channel, stamped: its `IpcResult`.
    pub fn call(&self, channel: &str, payload: Option<Value>) -> Pending<Value> {
        let payload = payload.map(|payload| self.stamp(channel, payload));
        self.host.dispatch(channel, payload)
    }

    fn stamp(&self, channel: &str, payload: Value) -> Value {
        let Value::Object(mut fields) = payload else {
            return payload;
        };
        if let Some(agent) = &self.acting_agent {
            // `withActingAgent(channel, payload, agentId)`.
            for stamp in crate::router::DOOR_STAMPS {
                fields.shift_remove(stamp);
            }
            if AGENT_ACTED_CHANNELS.contains(&channel) {
                fields.insert("actingAgentId".into(), Value::String(agent.clone()));
            }
        }
        if self.audience == Audience::External && MCP_CLIENT_MARKED_CHANNELS.contains(&channel) {
            fields.insert("actingMcpClient".into(), Value::Bool(true));
        }
        if PATHS_CHANNELS.contains(&channel) {
            fields.insert("pathsFrom".into(), self.paths_from.clone());
        }
        Value::Object(fields)
    }
}

/// A UUID, which every item id is (`UUID`, case-insensitive).
fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// `KEY`: `^\S+-\d+$`.
fn is_key(key: &str) -> bool {
    if key.chars().any(is_js_whitespace) {
        return false;
    }
    let digits = key.trim_end_matches(|c: char| c.is_ascii_digit());
    digits.len() < key.len()
        && digits
            .strip_suffix('-')
            .is_some_and(|prefix| !prefix.is_empty())
}

/// `resolveItemKeys(dispatch, args, names)`: the arguments with each key turned into its id, or
/// the sentence saying which named nothing.
async fn resolve_item_keys(
    dispatch: &Stamping,
    args: Value,
    names: &[&str],
) -> Result<Result<Value, String>, String> {
    let Value::Object(record) = &args else {
        return Ok(Ok(args));
    };
    if names.is_empty() {
        return Ok(Ok(args));
    }
    // Both spellings of one id is the tool's own refusal, by name.
    if names
        .iter()
        .filter(|name| record.contains_key(**name))
        .count()
        > 1
    {
        return Ok(Ok(args));
    }
    let mut resolved: Option<Map<String, Value>> = None;
    for name in names {
        let Some(Value::String(value)) = record.get(*name) else {
            continue;
        };
        if is_uuid(value) {
            continue;
        }
        let key = value.trim_matches(is_js_whitespace);
        if !is_key(key) {
            return Ok(Err(format!(
                "\"{value}\" is neither an item's id nor its key: an id is a UUID, and a key is a project's prefix, a hyphen and a number, like EO-486."
            )));
        }
        let answer = dispatch
            .call(RESOLVE_KEY_CHANNEL, Some(json!({ "key": key })))
            .await;
        if answer["ok"] != Value::Bool(true) {
            return Ok(Err(words(&answer["error"]["message"])));
        }
        let data = Js::of(&answer["data"]);
        let item_id = data.get("itemId")?;
        if item_id.is_null() {
            let problem = data.get("problem")?;
            return Ok(Err(if problem.is_nullish() {
                format!("\"{value}\" names no item.")
            } else {
                problem.to_js_string()
            }));
        }
        let mut next = resolved.unwrap_or_else(|| record.clone());
        match item_id.json() {
            Some(id) => {
                next.insert((*name).to_owned(), id.clone());
            }
            // `{...record, [name]: undefined}`, which no channel reads as given.
            None => {
                next.shift_remove(*name);
            }
        }
        resolved = Some(next);
    }
    Ok(Ok(resolved.map_or(args, Value::Object)))
}

// ── On the core ──────────────────────────────────────────────────────

/// A call stamped with where files may be named from and nothing else, which names no file: the
/// call without the grant. Every handler reads `pathsFrom` only to check the paths a call names
/// (`checkItemUploads`, `checkUploadPaths`), so taking it off one that names none changes no
/// answer, and lets the router answer it as a window's call would be.
fn without_unread_grant(payload: Option<Value>) -> Option<Value> {
    let Some(Value::Object(mut fields)) = payload else {
        return payload;
    };
    let only_the_grant = fields.contains_key("pathsFrom")
        && !fields.contains_key("actingAgentId")
        && !fields.contains_key("actingMcpClient");
    if only_the_grant && !names_paths(&fields) {
        fields.shift_remove("pathsFrom");
    }
    Some(Value::Object(fields))
}

/// Whether a call names a file by path: its own `paths`, or a plan's story's.
fn names_paths(fields: &Map<String, Value>) -> bool {
    let named = |fields: &Map<String, Value>| {
        fields
            .get("paths")
            .is_some_and(|paths| !matches!(paths, Value::Array(paths) if paths.is_empty()))
    };
    named(fields)
        || fields.get("stories").is_some_and(|stories| match stories {
            Value::Array(stories) => stories
                .iter()
                .any(|story| !matches!(story, Value::Object(story) if !named(story))),
            _ => true,
        })
}

/// The [`Host`] a running core gives its MCP hosts: a tool's channels through the router, or the
/// backend; the administrative host's rules over the core's store; the alias note in the settings.
pub struct OnTheCore {
    pub core: std::rc::Weak<crate::core::actor::Core>,
    pub writer: std::sync::Arc<crate::ported::write::Writer>,
    pub dispatch: std::sync::Arc<dyn super::ChannelDispatch>,
}

impl OnTheCore {
    fn store(&self) -> Option<crate::core::store::Store> {
        let core = self.core.upgrade()?;
        Some(crate::core::supervisor::install::store_on(
            &core,
            &self.writer,
        ))
    }
}

impl Host for OnTheCore {
    fn dispatch(&self, channel: &str, payload: Option<Value>) -> Pending<Value> {
        let payload = without_unread_grant(payload);
        let stamped = matches!(&payload, Some(Value::Object(fields))
            if crate::router::DOOR_STAMPS.iter().any(|stamp| fields.contains_key(*stamp)));
        let routed = self.dispatch.dispatch(channel, payload.clone());
        let writer = std::sync::Arc::clone(&self.writer);
        let channel = channel.to_owned();
        Box::pin(async move {
            let answered = match routed {
                Some(answer) => answer.await,
                None => Value::Null,
            };
            if !answered.is_null() {
                return answered;
            }
            // The backend takes a forwarded call as a window's and its stamps off with it, so a
            // stamped call the router does not answer goes to the backend's handler as EO's MCP
            // host dispatches it, stamps and all (`ask mcpDispatch`): an agent's press is never
            // recorded as the person's (invariant 11).
            if stamped {
                let asked = json!({ "channel": channel, "payload": payload });
                return match writer.ask("mcpDispatch", asked).await {
                    Ok(answer) => answer,
                    Err(error) => {
                        eprintln!(
                            "[eo-core] a tool's stamped call to {channel} was not answered: {error}"
                        );
                        json!({ "ok": false, "error": { "message": "Internal error" } })
                    }
                };
            }
            writer
                .forward(crate::router::Request {
                    window: "main".into(),
                    channel,
                    payload,
                })
                .await
        })
    }

    fn refuse(&self, tool: &str, args: &Value) -> Result<Option<String>, String> {
        let Some(store) = self.store() else {
            return Ok(None);
        };
        // `scenarioModuleWriteRefusal(db, tool, args) ?? approvedModuleTestWriteRefusal(db, tool, args)`.
        if let Some(refused) =
            crate::core::roles::scenario::scenario_module_write_refusal(&store, tool, args)
                .map_err(|thrown| thrown.0)?
        {
            return Ok(Some(refused));
        }
        crate::core::roles::assist::approved_module_test_write_refusal(&store, tool, args)
            .map_err(|thrown| thrown.0)
    }

    fn observe(&self, tool: &str, args: &Value, data: &Value) {
        let Some(store) = self.store() else {
            return;
        };
        if let Err(thrown) = crate::core::roles::scenario::record_scenario_approval_withdrawal(
            &store, tool, args, data,
        ) {
            // The call has run and its answer stands.
            eprintln!("[eo-core] observing {tool} failed: {}", thrown.0);
        }
    }

    fn record(&self, client: &str, tool: &str) {
        super::alias_use::record(&self.writer, client, tool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_but_two_is_run_here_and_a_channel_tool_on_its_channel() {
        let mut over_one_channel = 0;
        for tool in &catalog().tools {
            let canonical = canonical(&tool.name);
            if canonical == "eo_guide" {
                assert!(tool.channels.is_empty());
                continue;
            }
            // Left to the backend, for the reason `runs::of` gives.
            if canonical == "job_create" || canonical == "job_update" {
                assert!(super::super::runs::of(&canonical).is_none(), "{canonical}");
                continue;
            }
            let Some(ran) = super::super::runs::of(&canonical) else {
                panic!("{} is not run by the core", tool.name);
            };
            let Run::Channel(spec) = ran else {
                continue;
            };
            over_one_channel += 1;
            // Its own channel, and the key's where it takes an item's id: nothing else.
            assert_eq!(tool.channels[0], spec.channel, "{}", tool.name);
            assert!(
                tool.channels[1..]
                    .iter()
                    .all(|channel| channel == RESOLVE_KEY_CHANNEL),
                "{} reaches {:?}",
                tool.name,
                tool.channels
            );
        }
        assert!(over_one_channel > 120, "{over_one_channel}");
    }

    #[test]
    fn an_unread_grant_is_dropped_and_a_named_path_keeps_it() {
        let grant = json!({ "kind": "anywhere" });
        let unread = without_unread_grant(Some(
            json!({ "itemId": "x", "title": "t", "pathsFrom": grant }),
        ));
        assert_eq!(unread, Some(json!({ "itemId": "x", "title": "t" })));
        let empty = without_unread_grant(Some(
            json!({ "itemId": "x", "paths": [], "pathsFrom": grant }),
        ));
        assert_eq!(empty, Some(json!({ "itemId": "x", "paths": [] })));
        let named = Some(json!({ "itemId": "x", "paths": ["a.png"], "pathsFrom": grant }));
        assert_eq!(without_unread_grant(named.clone()), named);
        // Beside another stamp, the call is the backend's as it stands.
        let acted = Some(json!({ "itemId": "x", "pathsFrom": grant, "actingAgentId": "a" }));
        assert_eq!(without_unread_grant(acted.clone()), acted);
    }

    #[test]
    fn keys_and_ids_are_told_apart_as_the_typescript_tells_them() {
        assert!(is_uuid("01900000-0000-7000-8000-00000000AbCd"));
        assert!(!is_uuid("01900000-0000-7000-8000-00000000abc"));
        for key in ["EO-486", "A-1-23", "MY-PROJ-7", "é-1"] {
            assert!(is_key(key), "{key}");
        }
        for key in ["EO486", "EO-", "-486", "#486", "E O-1", "EO-48a"] {
            assert!(!is_key(key), "{key}");
        }
    }

    #[test]
    fn the_admin_host_stamps_only_the_agent_its_lease_names() {
        struct Nobody;
        impl Host for Nobody {
            fn dispatch(&self, _: &str, _: Option<Value>) -> Pending<Value> {
                Box::pin(std::future::ready(Value::Null))
            }
            fn refuse(&self, _: &str, _: &Value) -> Result<Option<String>, String> {
                Ok(None)
            }
            fn observe(&self, _: &str, _: &Value, _: &Value) {}
            fn record(&self, _: &str, _: &str) {}
        }
        let sent = json!({ "itemId": "i", "actingAgentId": "forged", "pathsFrom": { "kind": "anywhere" } });
        let leased = Stamping {
            host: Rc::new(Nobody),
            audience: Audience::Admin,
            acting_agent: Some("agent-a".into()),
            paths_from: default_paths_from(Audience::Admin),
        };
        let forged = crate::router::as_the_person(Some(sent)).unwrap_or_default();
        assert_eq!(
            leased.stamp("items:decide", forged.clone()),
            json!({ "itemId": "i", "actingAgentId": "agent-a" })
        );
        assert_eq!(
            leased.stamp("items:move", forged.clone()),
            json!({ "itemId": "i" })
        );
        let unleased = Stamping {
            acting_agent: None,
            ..leased
        };
        assert_eq!(
            unleased.stamp("items:decide", forged),
            json!({ "itemId": "i" })
        );
    }
}
