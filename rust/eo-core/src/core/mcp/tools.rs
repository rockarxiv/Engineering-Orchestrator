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

/// How a tool's answer is put into words (`ChannelToolSpec.render`).
type Render = fn(&Value, &Value) -> Result<Value, String>;
/// A refusal that arrived on a successful call (`ChannelToolSpec.refusal`), given EO's own name
/// for the tool.
type Refusal = fn(&Value, &str) -> Result<Option<String>, String>;

/// A `channelTool` run here: its channel, its renderer and its refusal.
pub struct Spec {
    pub channel: &'static str,
    render: Render,
    refusal: Option<Refusal>,
}

/// The tools the core runs, by EO's own name for each (`canonicalToolName`): both halves of an
/// aliased pair are the one spec. `eo_guide` is run here too, without a channel.
pub fn native(canonical: &str) -> Option<Spec> {
    let spec = |channel, render, refusal| {
        Some(Spec {
            channel,
            render,
            refusal,
        })
    };
    match canonical {
        // Reads.
        "jira_connections_list" => spec(
            "jiraConnections:list",
            |d, _| text(port::render_jira_connections(d.clone())),
            None,
        ),
        "jira_test" => spec(
            "jira:test",
            |d, _| text(port::render_jira_check(d.clone())),
            None,
        ),
        "jira_fields" => spec(
            "jira:fields",
            |d, _| text(port::render_jira_fields(d.clone())),
            None,
        ),
        "jira_statuses" => spec(
            "jira:statuses",
            |d, _| text(port::render_jira_statuses(d.clone())),
            None,
        ),
        "jira_outbox" => spec(
            "jira:outbox",
            |d, _| text(port::render_jira_outbox(d.clone())),
            None,
        ),
        "forge_detect" => spec(
            "forge:detect",
            |d, _| text(port::render_forge_detection(d.clone())),
            None,
        ),
        "mcp_servers_list" => spec(
            "mcpServers:list",
            |d, _| text(port::render_mcp_servers(d.clone())),
            None,
        ),
        "skills_list" => spec(
            "skills:list",
            |d, _| text(port::render_skills(d.clone())),
            None,
        ),
        "skill_versions_list" => spec(
            "skills:versions",
            |d, _| port::render_skill_versions(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "cli_tools_list" => spec(
            "cliTools:list",
            |d, _| text(port::render_cli_tools(d.clone())),
            None,
        ),
        "view_current" => spec(
            "view:current",
            |d, _| text(port::render_current_view(d.clone())),
            None,
        ),
        "projects_list" => spec(
            "projects:list",
            |d, _| text(port::render_projects(d.clone())),
            None,
        ),
        "repositories_list" => spec(
            "repositories:list",
            |d, _| text(port::render_repositories(d.clone())),
            None,
        ),
        "items_list" => spec(
            "items:list",
            |d, _| text(port::render_items(d.clone())),
            None,
        ),
        "items_list_archived" => spec(
            "items:listArchived",
            |d, _| text(port::render_items(d.clone())),
            None,
        ),
        "item_get" => spec(
            "items:getSections",
            |d, r| text(port::render_item(d.clone(), r.clone())),
            None,
        ),
        "inbox_list" => spec(
            "inbox:list",
            |d, _| text(port::render_inbox(d.clone())),
            None,
        ),
        "runs_list" => spec("runs:list", |d, _| text(port::render_runs(d.clone())), None),
        "runs_summary" => spec(
            "runs:summary",
            |d, _| text(port::render_run_summary(d.clone())),
            None,
        ),
        "memories_search" => spec(
            "memory:search",
            |d, _| text(port::render_memory_search(d.clone())),
            None,
        ),
        "memory_get" => spec(
            "memory:get",
            |d, _| port::render_memory_entry(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("ok")?.truthy() {
                    Ok(None)
                } else {
                    value_of(d, "problem")
                }
            }),
        ),
        "memory_consolidations_list" => spec(
            "memory:consolidations",
            |d, _| text(port::render_memory_consolidations(d.clone())),
            None,
        ),
        "engine_status" => spec(
            "engine:status",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "registry_get" => spec(
            "registry:get",
            |d, _| text(port::render_registry(d.clone())),
            None,
        ),
        "agents_list" => spec(
            "agents:listDetailed",
            |d, _| text(port::render_agents(d.clone())),
            None,
        ),
        "pipelines_list" => spec(
            "pipelines:list",
            |d, _| text(port::render_pipelines(d.clone())),
            None,
        ),
        "pipeline_get" => spec(
            "pipelineSteps:list",
            |d, _| text(port::render_pipeline(d.clone())),
            None,
        ),
        "modules_list" => spec(
            "modules:list",
            |d, _| text(port::render_modules(d.clone())),
            None,
        ),
        "module_versions_list" => spec(
            "moduleVersions:list",
            |d, _| port::render_module_versions(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "module_version_get" => spec(
            "moduleVersions:get",
            |d, _| port::render_module_version(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("version")?.is_null() {
                    value_of(d, "problem")
                } else {
                    Ok(None)
                }
            }),
        ),
        "module_tests_list" => spec(
            "moduleTests:list",
            |d, _| port::render_module_tests(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "settings_read" => spec(
            "settings:get",
            |d, _| text(port::render_settings(d.clone())),
            None,
        ),
        "guardrails_get" => spec(
            "guards:get",
            |d, _| text(port::render_guards(d.clone())),
            None,
        ),
        "workspace_list" => spec(
            "workspaces:list",
            |d, _| text(port::render_workspaces(d.clone())),
            None,
        ),
        "pipeline_validate" => spec(
            "pipeline:validate",
            |d, _| text(port::render_pipeline_problems(d.clone())),
            None,
        ),
        "pipeline_versions" => spec(
            "pipeline:versions",
            |d, _| text(port::render_pipeline_versions(d.clone())),
            None,
        ),
        "pipeline_update_conflict" => spec(
            "pipeline:updateConflict",
            |d, _| port::render_update_conflict(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("conflict")?.is_null() {
                    value_of(d, "problem")
                } else {
                    Ok(None)
                }
            }),
        ),
        // Writes.
        "comment_pin" => spec(
            "comments:setPinned",
            |d, _| text(port::render_comment_pinned(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("found")?.truthy() {
                    Ok(None)
                } else {
                    port::render_comment_pinned(d.clone()).map(Some)
                }
            }),
        ),
        "item_move" => spec(
            "items:move",
            |d, _| text(port::render_moved(d.clone())),
            Some(|d, tool| {
                let data = Js::of(d);
                let problem = data.get("problem")?;
                if problem.is_null() {
                    active_run_refusal("move", tool, data.get("blockedByActiveRun")?.truthy())
                } else {
                    Ok(Some(format!(
                        "{} pipeline_get lists a pipeline's steps and which of them work enters on. Nothing has changed.",
                        problem.to_js_string()
                    )))
                }
            }),
        ),
        "item_decide" => spec(
            "items:decide",
            |d, _| text(port::render_decided(d.clone())),
            Some(|d, _| value_of(d, "problem")),
        ),
        "item_move_to_version" => spec(
            "items:moveToVersion",
            |d, _| text(port::render_moved_to_version(d.clone())),
            Some(|d, _| {
                let data = Js::of(d);
                let problem = data.get("problem")?;
                Ok((!problem.is_null())
                    .then(|| format!("{} Nothing has changed.", problem.to_js_string())))
            }),
        ),
        "item_hold" => spec(
            "items:hold",
            |d, _| text(port::render_held(d.clone())),
            Some(|d, tool| {
                active_run_refusal("hold", tool, Js::of(d).get("blockedByActiveRun")?.truthy())
            }),
        ),
        "item_resume" => spec(
            "items:resume",
            |d, _| text(port::render_resumed(d.clone())),
            Some(|d, tool| {
                active_run_refusal(
                    "resume",
                    tool,
                    Js::of(d).get("blockedByActiveRun")?.truthy(),
                )
            }),
        ),
        "item_archive" => spec(
            "items:setArchived",
            |d, _| text(port::render_archived(d.clone())),
            None,
        ),
        "run_cancel" => spec(
            "runs:cancel",
            |d, _| text(port::render_run_cancelled(d.clone())),
            None,
        ),
        "engine_pause" => spec(
            "engine:pause",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "engine_resume" => spec(
            "engine:resume",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "pipeline_suggest" => spec(
            "pipelines:suggest",
            |d, _| text(port::render_suggested(d.clone())),
            None,
        ),
        "pipeline_move_step_items" => spec(
            "pipeline:moveStepItems",
            |d, _| text(port::render_step_items_moved(d.clone())),
            None,
        ),
        "settings_write" => spec(
            "settings:set",
            |d, _| text(port::render_settings_written(d.clone())),
            None,
        ),
        "memory_consolidate_now" => spec(
            "memory:consolidateNow",
            |d, _| port::render_memory_consolidate_now(d.clone()),
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("outcome")?.is_str("refused") {
                    value_of(d, "message")
                } else {
                    Ok(None)
                }
            }),
        ),
        "workspace_create" => spec(
            "workspaces:create",
            |d, _| text(port::render_workspace_created(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing was attached: ", " Nothing has changed.")),
        ),
        "workspace_update" => spec(
            "workspaces:update",
            |d, _| text(port::render_workspace_updated(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing changed: ", "")),
        ),
        "repository_create" => spec(
            "repositories:create",
            |d, _| text(port::render_repository_created(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing was attached: ", " Nothing has changed.")),
        ),
        "repository_update" => spec(
            "repositories:update",
            |d, _| text(port::render_repository_updated(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing changed: ", "")),
        ),
        "mcp_server_save" => spec(
            "mcpServers:save",
            |d, _| text(port::render_mcp_server_saved(d.clone())),
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        "mcp_server_set_enabled" => spec(
            "mcpServers:setEnabled",
            |d, _| text(port::render_mcp_server_switched(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("server")?.is_null() {
                    problem_sentence(d, "Nothing was switched: ", " Nothing has changed.")
                } else {
                    Ok(None)
                }
            }),
        ),
        "skill_set_locked" => spec(
            "skills:setLocked",
            |d, _| text(port::render_skill_locked(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("skill")?.is_null() {
                    problem_sentence(d, "Nothing was changed: ", " Nothing has changed.")
                } else {
                    Ok(None)
                }
            }),
        ),
        "cli_tool_save" => spec(
            "cliTools:save",
            |d, _| text(port::render_cli_tool_saved(d.clone())),
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        // Destructive.
        "item_delete" => spec("items:delete", deleted, Some(not_deleted)),
        _ => None,
    }
}

/// A renderer's string as the text.
#[allow(clippy::needless_pass_by_value)]
fn text(rendered: Result<String, String>) -> Result<Value, String> {
    rendered.map(Value::String)
}

/// `data[key]`, as a refusal reads it: null and undefined are no refusal (`?? null`).
fn value_of(data: &Value, key: &str) -> Result<Option<String>, String> {
    let data = Js::of(data);
    let value = data.get(key)?;
    Ok((!value.is_nullish()).then(|| value.to_js_string()))
}

/// `data[flag] ? null : `${before}${data.problem ?? "it refused."}${after}``.
fn unless(data: &Value, flag: &str, before: &str, after: &str) -> Result<Option<String>, String> {
    if Js::of(data).get(flag)?.truthy() {
        return Ok(None);
    }
    problem_sentence(data, before, after)
}

/// `${before}${data.problem ?? "it refused."}${after}`.
fn problem_sentence(data: &Value, before: &str, after: &str) -> Result<Option<String>, String> {
    let data = Js::of(data);
    let problem = data.get("problem")?;
    let problem = if problem.is_nullish() {
        "it refused.".to_owned()
    } else {
        problem.to_js_string()
    };
    Ok(Some(format!("{before}{problem}{after}")))
}

/// `activeRunRefusal(verb, tool, blocked)`.
fn active_run_refusal(verb: &str, tool: &str, blocked: bool) -> Result<Option<String>, String> {
    if !blocked {
        return Ok(None);
    }
    desktop_supervisor_rs::port::blocked_by_active_run_refusal(
        format!("{verb} the ticket"),
        json!({ "tool": tool }),
    )
    .map(Some)
}

/// `ticket_delete`'s `render`.
fn deleted(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let jira = data.get("jira")?;
    let jira = if jira.is_null() {
        String::new()
    } else {
        let problem = jira.get("problem")?;
        let problem = if problem.is_null() {
            String::new()
        } else {
            format!(" ({})", problem.to_js_string())
        };
        format!(
            " Jira: {}/{} deleted{problem}.",
            jira.get("deleted")?.to_js_string(),
            jira.get("attempted")?.to_js_string()
        )
    };
    let leftover = data.get("leftoverWorktrees")?;
    let leftover = if leftover.get("length")?.to_number() == 0.0 {
        String::new()
    } else {
        let mut entries = Vec::new();
        for entry in leftover.array_for("map", "leftoverWorktrees")? {
            let entry = Js::of(entry);
            entries.push(format!(
                "{} ({})",
                entry.get("path")?.to_js_string(),
                entry.get("problem")?.to_js_string()
            ));
        }
        format!(" Still on disk: {}", entries.join("; "))
    };
    Ok(Value::String(format!(
        "Deleted {} ticket(s).{jira}{leftover}",
        data.get("deletedCount")?.to_js_string()
    )))
}

/// `ticket_delete`'s `refusal`.
fn not_deleted(d: &Value, tool: &str) -> Result<Option<String>, String> {
    let data = Js::of(d);
    if data.get("deleted")?.truthy() {
        return Ok(None);
    }
    if data.get("blockedByUncommittedWork")?.truthy() {
        return Ok(Some(format!(
            "EO did not delete it: a worktree holds uncommitted changes that exist nowhere else. Call {tool} again with discardUncommitted: true only if losing that work is intended. Nothing has changed."
        )));
    }
    if data.get("blockedByActiveRun")?.truthy() {
        return active_run_refusal("delete", tool, true);
    }
    problem_sentence(d, "EO did not delete it: ", " Nothing has changed.")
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
/// or a tool in [`native`] whose channel no host stamps, or which the core's own channels answer
/// stamps and all (`channels::CHANNELS`; the router hands a stamped call to any other back).
pub fn answered_here(call: &Call) -> bool {
    let Some(tool) = tool_named(&call.name, call.audience) else {
        return true;
    };
    let canonical = canonical(&tool.name);
    if canonical == "eo_guide" {
        return true;
    }
    native(&canonical).is_some_and(|spec| {
        !stamped_channel(spec.channel) || crate::core::channels::CHANNELS.contains(&spec.channel)
    })
}

// ── The run ──────────────────────────────────────────────────────────

/// What a tool answers before `callTool` puts it on the wire (`ToolOutcome`).
enum Outcome {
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

    let dispatch = Stamping {
        host: Rc::clone(&host),
        audience: call.audience,
        acting_agent: call.acting_agent.clone(),
        paths_from: call.paths_from.clone(),
    };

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

    let outcome = if canonical == "eo_guide" {
        guide(&resolved)
    } else {
        let Some(spec) = native(&canonical) else {
            return Err(format!("{} is not run by the core", tool.name));
        };
        run(&spec, tool, &canonical, resolved, &dispatch).await?
    };
    let (text, data, refused) = match outcome {
        Outcome::Answered {
            text,
            data,
            refused,
        } => (text, data, refused),
        Outcome::Failed { message, issues } => {
            let detail = if issues.is_empty() {
                String::new()
            } else {
                format!("\n{}", bullets(&issues))
            };
            return Ok(error_result(format!("{message}{detail}")));
        }
    };

    if admin {
        host.observe(&canonical, &args, &data);
    }

    let shaped = port::to_legacy_shape(data)?;
    if tool.read && !refused && is_plain_object(&shaped) {
        let narrowed = if narrowing.is_null() {
            match &text {
                Value::String(text) => port::within_budget(
                    text.clone(),
                    shaped.clone(),
                    tool.list.clone(),
                    canonical.clone(),
                )?,
                _ => None,
            }
        } else {
            Some(port::narrow_answer(
                shaped.clone(),
                tool.list.clone(),
                narrowing,
            )?)
        };
        if let Some(answer) = narrowed {
            return Ok(result(answer["text"].clone(), answer["data"].clone()));
        }
    }
    let structured = if is_plain_object(&shaped) {
        shaped
    } else {
        json!({ "result": shaped })
    };
    Ok(result(text, structured))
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

/// `spelledTool`'s `run`, for a tool in [`native`].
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

    let void = port::is_void_channel(json!(spec.channel))?;
    let mut payload = if void { None } else { Some(shaped) };
    if ACTOR_SCOPED_CHANNELS.contains(&spec.channel)
        && let Some(Value::Object(fields)) = &mut payload
    {
        fields.shift_remove(ACTING_DEVICE_KEY);
    }
    // Never an agent by its own say-so (EO-585): the host stamps who is asking below this.
    let payload = crate::router::as_the_person(payload);
    let answer = dispatch.call(spec.channel, payload.clone()).await;
    if answer["ok"] != Value::Bool(true) {
        let error = &answer["error"];
        let mut message = words(&error["message"]);
        let issues = error["issues"]
            .as_array()
            .map(|issues| issues.iter().map(words).collect())
            .unwrap_or_default();
        // The channel's check is the schema the TypeScript's tool parses with first, so its
        // refusal of the payload is the tool's.
        if translated && message == format!("Invalid request payload for \"{}\"", spec.channel) {
            message = format!("Invalid arguments for \"{canonical}\".");
        }
        return Ok(Outcome::Failed { message, issues });
    }
    let data = answer["data"].clone();
    let refusal = match spec.refusal {
        Some(refusal) => refusal(&data, canonical)?,
        None => None,
    };
    let request = payload.unwrap_or(Value::Null);
    let text = match &refusal {
        Some(refused) => Value::String(refused.clone()),
        None => (spec.render)(&data, &request)?,
    };
    Ok(Outcome::Answered {
        text,
        data,
        refused: refusal.is_some(),
    })
}

/// `dispatchAs(actingAgentId, pathsFrom, audience, through)`: the host's stamps, below every
/// tool.
struct Stamping {
    host: Rc<dyn Host>,
    audience: Audience,
    acting_agent: Option<String>,
    paths_from: Value,
}

impl Stamping {
    fn call(&self, channel: &str, payload: Option<Value>) -> Pending<Value> {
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
            // stamped call never goes there from here ([`answered_here`] keeps every tool that
            // would need it with the backend).
            if stamped {
                eprintln!(
                    "[eo-core] a tool's stamped call to {channel} has no answer in the core; it was not handed to the backend as the person's"
                );
                return json!({ "ok": false, "error": { "message": "Internal error" } });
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
    fn every_native_tool_is_the_catalogues_tool_on_its_channel() {
        let mut seen = 0;
        for tool in &catalog().tools {
            let canonical = canonical(&tool.name);
            if canonical == "eo_guide" {
                assert!(tool.channels.is_empty());
                continue;
            }
            let Some(spec) = native(&canonical) else {
                continue;
            };
            seen += 1;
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
            // A stamped channel is run here only where the core's own channels take the stamps
            // (invariant 11): a stamped call handed to the backend as a window's loses them.
            assert!(
                !stamped_channel(spec.channel)
                    || crate::core::channels::CHANNELS.contains(&spec.channel),
                "{} is stamped on {}",
                tool.name,
                spec.channel
            );
        }
        assert!(seen > 60, "{seen}");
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
