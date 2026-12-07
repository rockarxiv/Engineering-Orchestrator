//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of agents:*, skills:*, agentAttachments:*, cliTools:*, agentCliTools:*, mcpServers:*, mcp:*, connectors:*, roleActions:*, providers:*.
//!
//! Ported, each over `cli_tools`, `agent_cli_tools` and `agents` and nothing else, and each
//! announced as `announcePipeline` announces it (`config:changed`, whatever the handler answered):
//!
//! - `cliTools:save` — `saveCliToolCommand` (`ipc/cliToolCommands.ts`) over `saveCliTool`
//!   (`db/repos/cliToolsRepo.ts`) and `readCliToolDraft` (`packages/core/src/schemas/cliTools.ts`).
//! - `cliTools:archive` and `cliTools:restore` — `archiveCliTool` and `restoreCliTool`.
//! - `agentCliTools:set` — `setAgentCliTool`, answering `getAgentCliTools`.
//! - `agentCliTools:assign` — `assignCliTools`: the adds and the ticks in one transaction, a
//!   refused row leaving nothing written.
//!
//! None of these is section-locked (`SECTION_LOCKED_CHANNELS` names none of them, so
//! `sectionLockFor` answers before asking the backend's memory), and a row here grants nothing:
//! a CLI is information an agent reads, never an `allowedTools` entry (invariant 11). These are a
//! person's channels; the window is the person.
//!
//! Ported as well, the section-locked writes whose handlers are otherwise the database's alone,
//! each announced as `announcePipeline` announces it, and each made as `handleIpcRequest` makes it
//! for a window: the payload as the shell's door hands it on (`withActingAgent(channel, payload,
//! undefined)`, which takes off any `actingAgentId` a window sent, so every write here is the
//! person's), after the router's door has asked the section lock before anything read the
//! payload (`router::Door`, rust/W8.md M1a), then the contract's check:
//!
//! - `agentAttachments:set` — `setAgentAttachmentCommand` over `setAgentAttachment`
//!   (`db/repos/agentAttachmentsRepo.ts`), over `agents`, `mcp_servers`, `skills`,
//!   `agent_mcp_servers` and `agent_skills`. Who may widen a tool surface is unchanged
//!   (invariant 11): this is the window's door, which is the person's, and the system agent's
//!   `eo_admin` tool still reaches the backend's handler.
//! - `skills:setEnabled` and `skills:archive` — `setSkillEnabled` and `archiveSkill`
//!   (`db/repos/skillsRepo.ts`): the row changed and its version filed (`skill_versions`, EO-714)
//!   in one transaction. The author is the person, whom a lock never refuses.
//! - `skills:setLocked` — `setSkillLocked`, and on an unlock `releaseHeldSkillCopies`: each copy
//!   the record sent while the lock kept it out (`held_skill_copies`, oldest first), read through
//!   `SkillCopySchema` (one that fails it passed over) and written as `upsertReplicaSkill` writes
//!   it, each in its own transaction after the unlock has committed — unless a person's lock, on
//!   the row or on the local skill holding its slug, still keeps it out. A local skill holding the
//!   slug stands aside (archived, its slug moved, the record's `archive` version filed); the
//!   copy's carried versions are filed under the sender's ids, and a `sync` version where the copy
//!   changed what a person reads (`versionCopy`).
//! - `skills:save` — `saveSkillCommand`: the scope picked asked about (`missingScope`, a
//!   workspace's config parsed by its kind's schema as `getWorkspace` parses it), then `saveSkill`
//!   for the person (`readSkillDraft`; the slug asked for, kept, or allocated as
//!   `allocateSkillSlugs` allocates it; the switches and the scope kept where the draft says
//!   nothing; `projectOfScope`; the `create` or `edit` version), then the held copies released as
//!   an unlock releases them.
//!
//! Every skill write files its version as `appendVersion` does ([`append_version`]).
//!
//! And the role actions and the copy of an agent, section-locked as the others are (`agents`):
//!
//! - `roleActions:save` — `saveRoleActionCommand`: a definition through `saveActionDefinition`
//!   (`readActionDefinitionDraft`, told what the installed packs ship by `super::registry`), or,
//!   with no `results`, the pair's learning review setting alone (`saveLearningReviewSetting`,
//!   which asks `actionFactsFor` of the registry in force); `learningReview` as
//!   `actionLearningReviewed` answers it. Two of its questions are ajv's, and a request that turns
//!   on one this cannot vouch for is handed back to the backend whole once the door's lock has
//!   passed it ([`Writer::forward`]): whether a draft's `fields` compile (`fieldProblems`), answered here
//!   only for a grammar of plain keywords ajv certainly compiles; and, for a setting alone on a
//!   pair that only the role's own stored definition makes an action, whether that definition's
//!   answer document compiles (`compiledSchemaFor`).
//! - `roleActions:delete` — `deleteRoleActionCommand`: refused while a step uses the definition
//!   (`actionUses`' walk for the one pair: live pipelines' agent steps by their agent's kind, and
//!   every older version unfinished work is on, `olderVersionsInUse`), else the row and its
//!   setting removed.
//! - `agents:customise` — `customiseAgent` over `saveAgent`, registered by [`register_prompted`]
//!   with the backend's prompts directory ([`PROMPTED_CHANNELS`]): the copy meets `saveAgent`'s
//!   refusals (the organisation's backends, `readPolicy`; a system agent), gets its prompt
//!   provenance (`loadRolePrompt`, `promptHash`) and `withMemoryNoteGrant` as any new agent does,
//!   then its source's attachments (`setAgentAttachment`) and the project's current steps that
//!   named the source, in one transaction. The lock a rewrite of each of those pipelines would
//!   meet (`sectionLockFor(db, "pipeline:save", { pipelineId })`) is asked as the door asks its
//!   own ([`Writer::section_lock`]). Where
//!   the published policy carries MCP server definitions, whether `OrganisationPolicySchema` reads
//!   it at all is the backend's schema's to say, and a binding that turns on it is handed back.
//!   Announced only when a copy was made, as its handler does. The grant it writes is the one
//!   every new agent is given, made at the person's door: no agent widens its own tool surface
//!   here (invariant 11).
//!
//! Left with the backend, because each needs what only the backend holds, or more than this group
//! has ported:
//!
//! - `skills:restoreVersion` goes through the record (`recordFor(db).restoreSkillVersion`), which
//!   for a skill the organisation's record holds is the organisation's server — decided by the
//!   database and by `isTheRecord`, the backend's memory, not by the request, so not a partial.
//! - `agents:save` and `agents:setBinding` ask the runtimes whether this machine's sandbox can
//!   start (`saveAgentChecked`, `setAgentBindingChecked`: they spawn the backend's binary), so they
//!   are the core's, with this group's helpers (`crate::core::channels::backends`, rust/W8.md
//!   C4b); `agents:archive` and `agents:delete` cancel the agent's runs through the engine.
//! - `mcpServers:save`, `mcpServers:setEnabled`, `mcpServers:archive`, `connectors:connectToken`
//!   and `connectors:disconnect` have moved to `connectors.rs`; the server-secret writes
//!   (`mcpServers:setSecret`, `clearSecret`, `revealSecret`) to `secrets.rs`.
//!   `connectors:connectOAuth` stays with the backend: it opens a browser and waits on the
//!   network.
//! - `mcp:setConfig`, `mcp:regenerateToken` and `mcp:registerWith`: EO's own MCP server, held in
//!   the backend's memory (`resources.mcp`), its token, and other programs' configuration files
//!   on disk.
//! - Not writes, and none of them the database's alone: `providers:capabilities` (asks the
//!   backend's CLI for live models), `providers:sandbox` (starts the sandbox once),
//!   `cliTools:detect` and `cliTools:draft` (look at this machine's PATH and run `--help`), all
//!   the core's under `core` (`crate::core::channels::backends`); `mcp:getStatus` and
//!   `mcp:detectClients`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::{Map, Value, json};

use super::registry;
use super::store::Store;
use super::write::Writer;
use super::{expected, js, js_trim, object};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 12] = [
    "cliTools:save",
    "cliTools:archive",
    "cliTools:restore",
    "agentCliTools:set",
    "agentCliTools:assign",
    "agentAttachments:set",
    "skills:setEnabled",
    "skills:archive",
    "skills:setLocked",
    "skills:save",
    "roleActions:save",
    "roleActions:delete",
];

/// `CLI_TOOL_NAME_MAX` and `CLI_TOOL_DESCRIPTION_MAX` (`packages/core/src/schemas/cliTools.ts`).
const NAME_MAX: usize = 80;
const DESCRIPTION_MAX: usize = 500;
const NO_SUCH_TOOL: &str = "That command-line tool no longer exists.";
const NO_SUCH_AGENT: &str = "That agent no longer exists.";
const NO_SUCH_SKILL: &str = "That skill no longer exists.";
const NO_SUCH_SERVER: &str = "That MCP server no longer exists.";

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    // Every read is made inside the write's own transaction, as the TypeScript's are.
    let _ = store;
    let save = Arc::clone(&writer);
    let archive = Arc::clone(&writer);
    let restore = Arc::clone(&writer);
    let set = Arc::clone(&writer);
    let assign = Arc::clone(&writer);
    let attach = Arc::clone(&writer);
    let enable = Arc::clone(&writer);
    let retire = Arc::clone(&writer);
    let lock = Arc::clone(&writer);
    let save_skill_writer = Arc::clone(&writer);
    let role_save = Arc::clone(&writer);
    let role_delete = writer;
    router
        // `saveCliToolCommand`: the problems joined a line each, or the row as it now stands.
        .with("cliTools:save", move |request: Request| -> Answer {
            super::answer(&request, save_payload, |draft| {
                let saved = save.write(|transaction| {
                    save_tool(transaction, &draft, save.now(), &|| save.new_id())
                })?;
                save.push("config:changed", json!({}));
                Ok(match saved {
                    Ok(tool) => {
                        json!({ "saved": true, "cliTool": tool_view(&tool)?, "problem": null })
                    }
                    Err(problems) => {
                        json!({ "saved": false, "cliTool": null, "problem": problems.join("\n") })
                    }
                })
            })
        })
        // `archiveCliToolCommand`.
        .with("cliTools:archive", move |request: Request| -> Answer {
            super::answer(&request, id_payload, |id| {
                let found = archive
                    .write(|transaction| set_archived(transaction, &id, true, archive.now()))?;
                archive.push("config:changed", json!({}));
                Ok(if found {
                    json!({ "archived": true, "problem": null })
                } else {
                    json!({ "archived": false, "problem": NO_SUCH_TOOL })
                })
            })
        })
        // `restoreCliToolCommand`.
        .with("cliTools:restore", move |request: Request| -> Answer {
            super::answer(&request, id_payload, |id| {
                let found = restore
                    .write(|transaction| set_archived(transaction, &id, false, restore.now()))?;
                restore.push("config:changed", json!({}));
                Ok(if found {
                    json!({ "restored": true, "problem": null })
                } else {
                    json!({ "restored": false, "problem": NO_SUCH_TOOL })
                })
            })
        })
        // `setAgentCliToolCommand`.
        .with("agentCliTools:set", move |request: Request| -> Answer {
            super::answer(&request, tick_payload, |tick| {
                let ticked = set.write(|transaction| set_tick(transaction, &tick, set.now()))?;
                set.push("config:changed", json!({}));
                Ok(match ticked {
                    Ok(ids) => json!({
                        "attachments": { "agentId": tick.agent_id, "cliToolIds": ids_view(&ids)? },
                        "problem": null,
                    }),
                    Err(problem) => json!({ "attachments": null, "problem": problem }),
                })
            })
        })
        // `assignAgentCliToolsCommand`.
        .with("agentCliTools:assign", move |request: Request| -> Answer {
            super::answer(&request, assign_payload, |assignment| {
                let assigned = assign.write(|transaction| {
                    assign_tools(transaction, &assignment, assign.now(), &|| assign.new_id())
                })?;
                assign.push("config:changed", json!({}));
                Ok(match assigned {
                    Ok((added, ticks)) => json!({
                        "applied": true,
                        "problem": null,
                        "added": added.iter().map(tool_view).collect::<Result<Vec<_>, _>>()?,
                        "ticks": ticks
                            .iter()
                            .map(|(agent, tool, attached)| -> Result<Value, String> {
                                Ok(json!({
                                    "agentId": agent,
                                    "cliToolId": text(tool, "cli_tools.id")?,
                                    "attached": attached,
                                }))
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                    }),
                    Err(problem) => {
                        json!({ "applied": false, "problem": problem, "added": [], "ticks": [] })
                    }
                })
            })
        })
        // `setAgentAttachmentCommand`.
        .with("agentAttachments:set", move |request: Request| -> Answer {
            locked(&attach, request, attachment_payload, |writer, tick| {
                let ticked = match writer.write(|transaction| {
                    let now = writer.now();
                    set_attachment(transaction, &tick, now, now)
                })? {
                    Ticked::Refused(problem) => Err(problem),
                    Ticked::Done(attachments) => Ok(attachments?),
                };
                writer.push("config:changed", json!({}));
                Ok(match ticked {
                    Ok((servers, skills)) => {
                        match (
                            texts(&servers, "mcp_servers.id"),
                            texts(&skills, "skills.id"),
                        ) {
                            (Ok(servers), Ok(skills)) => Some(json!({
                                "attachments": {
                                    "agentId": tick.agent_id,
                                    "mcpServerIds": servers,
                                    "skillIds": skills,
                                },
                                "problem": null,
                            })),
                            _ => None,
                        }
                    }
                    Err(problem) => Some(json!({ "attachments": null, "problem": problem })),
                })
            })
        })
        // `setSkillEnabledCommand`.
        .with("skills:setEnabled", move |request: Request| -> Answer {
            locked(&enable, request, switch_payload, |writer, (id, enabled)| {
                let action = if enabled { "enable" } else { "disable" };
                let written = writer.write(|transaction| {
                    write_skill(
                        transaction,
                        &id,
                        action,
                        Change::Enabled(enabled),
                        writer.now(),
                        &|| writer.new_id(),
                    )
                })?;
                writer.push("config:changed", json!({}));
                Ok(skill_answer(written))
            })
        })
        // `archiveSkillCommand`.
        .with("skills:archive", move |request: Request| -> Answer {
            locked(&retire, request, id_payload, |writer, id| {
                let now = writer.now();
                let written = writer.write(|transaction| {
                    write_skill(
                        transaction,
                        &id,
                        "archive",
                        Change::Archived(now),
                        now,
                        &|| writer.new_id(),
                    )
                })?;
                writer.push("config:changed", json!({}));
                Ok(Some(match written {
                    Ok(_) => json!({ "archived": true, "problem": null }),
                    Err(problem) => json!({ "archived": false, "problem": problem }),
                }))
            })
        })
        // `setSkillLockedCommand`: an unlock also writes every copy the lock held out.
        .with("skills:setLocked", move |request: Request| -> Answer {
            locked(&lock, request, lock_payload, |writer, (id, locked)| {
                let action = if locked { "lock" } else { "unlock" };
                let written = writer.write(|transaction| {
                    write_skill(
                        transaction,
                        &id,
                        action,
                        Change::Locked(locked),
                        writer.now(),
                        &|| writer.new_id(),
                    )
                })?;
                if written.is_ok() && !locked {
                    release_held_copies(writer)?;
                }
                writer.push("config:changed", json!({}));
                Ok(skill_answer(written))
            })
        })
        // `saveSkillCommand`.
        .with("skills:save", move |request: Request| -> Answer {
            locked(
                &save_skill_writer,
                request,
                skill_draft_payload,
                save_skill_command,
            )
        })
        // `saveRoleActionCommand`.
        .with("roleActions:save", move |request: Request| -> Answer {
            locked_or_back(&role_save, request, role_action_payload, save_role_action)
        })
        // `deleteRoleActionCommand`.
        .with("roleActions:delete", move |request: Request| -> Answer {
            locked(
                &role_delete,
                request,
                role_action_key_payload,
                delete_role_action,
            )
        })
}

// ── The door, and the lock ───────────────────────────────────────────

/// The keys a window may not set, which the shell's door takes off every payload
/// (`withActingAgent`): `ACTING_AGENT_KEY`, `PATHS_FROM_KEY` and `ACTING_MCP_CLIENT_KEY`.
const DOOR_KEYS: [&str; 3] = ["actingAgentId", "pathsFrom", "actingMcpClient"];

/// `withActingAgent(channel, payload, undefined)`: an object's payload without the keys only a
/// door may stamp, and any other payload as it is.
pub(crate) fn as_the_person(payload: Option<&Value>) -> Option<Value> {
    match payload {
        Some(Value::Object(fields)) => Some(Value::Object(
            fields
                .iter()
                .filter(|(key, _)| !DOOR_KEYS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )),
        other => other.cloned(),
    }
}

/// What a write answers: the response, or `None` for a response that fails its own schema.
type Written = Result<Option<Value>, String>;

/// `handleIpcRequest` for a section-locked channel, as a window reaches it, after the router's
/// door has asked the section lock (`router::Door`, before the payload is read, so a locked
/// section refuses whatever was sent): the payload as the door hands it on, the contract's
/// check, and the handler, whose answer is held to the response schema.
///
/// A response that fails the schema is answered as the backend the recordings come from answers
/// it, with `String(error)`: `Error: Handler for "<channel>" returned a response that fails its
/// own schema` (`knowledge.rs` says why). Anything else the handler throws — a JSON column that
/// does not parse, where the backend says what `JSON.parse` said — is `Internal error`, as a
/// packaged backend says it.
fn locked<P: Send + 'static>(
    writer: &Arc<Writer>,
    request: Request,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    write: fn(&Writer, P) -> Written,
) -> Answer {
    door(writer, request, check, move |writer, payload| {
        Handled::Written(write(writer, payload))
    })
}

/// What a write did with a request it could not answer exactly: written here, or handed back to
/// the backend whole, whose door asks the section lock again.
enum Handled {
    Written(Written),
    Back,
}

/// [`locked`], for a write that may learn only from what it is sent or reads that the backend
/// must answer this request ([`Writer::forward`]).
fn locked_or_back<P: Send + 'static>(
    writer: &Arc<Writer>,
    request: Request,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    write: fn(&Writer, P) -> Handled,
) -> Answer {
    door(writer, request, check, write)
}

fn door<P: Send + 'static>(
    writer: &Arc<Writer>,
    request: Request,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    write: impl FnOnce(&Writer, P) -> Handled + Send + 'static,
) -> Answer {
    let writer = Arc::clone(writer);
    Box::pin(async move {
        let payload = as_the_person(request.payload.as_ref());
        let channel = request.channel.clone();
        let internal = json!({ "ok": false, "error": { "message": "Internal error" } });
        match check(payload.as_ref()) {
            Err(issues) => super::refused(&channel, issues),
            Ok(payload) => match write(&writer, payload) {
                Handled::Back => writer.forward(request).await,
                Handled::Written(Ok(Some(data))) => super::ok(data),
                Handled::Written(Ok(None)) => json!({
                    "ok": false,
                    "error": {
                        "message": format!(
                            "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                        ),
                    },
                }),
                Handled::Written(Err(error)) => {
                    eprintln!("[eo-shell] {channel} could not be written: {error}");
                    internal
                }
            },
        }
    })
}

// ── The payloads, as the contract's zod schemas read them ────────────

/// `CliToolDraftSchema`, or its `.omit({ id: true })` for an assignment's adds.
struct Draft {
    id: Option<String>,
    name: String,
    command: String,
    description: String,
}

struct Tick {
    agent_id: String,
    cli_tool_id: String,
    attached: bool,
}

struct AgentTicks {
    agent_id: String,
    give: Vec<String>,
    take: Vec<String>,
}

struct Assignment {
    add: Vec<Draft>,
    agents: Vec<AgentTicks>,
}

/// `z.string()`.
pub(crate) fn string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.boolean()`.
pub(crate) fn boolean(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<bool> {
    match fields.get(key) {
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    }
}

/// `z.array(z.string())`: every element's issue, in order.
fn strings(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Vec<String>> {
    match fields.get(key) {
        Some(Value::Array(items)) => {
            let before = issues.len();
            let texts: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.clone()),
                    other => {
                        issues.push(expected("string", Some(other)));
                        None
                    }
                })
                .collect();
            (issues.len() == before).then_some(texts)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// `z.array(item)`: each element an object read by `item`, every issue in order.
fn objects<T>(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
    item: impl Fn(&Map<String, Value>, &mut Vec<String>) -> Option<T>,
) -> Option<Vec<T>> {
    match fields.get(key) {
        Some(Value::Array(items)) => {
            let before = issues.len();
            let read: Vec<T> = items
                .iter()
                .filter_map(|element| match element {
                    Value::Object(fields) => item(fields, issues),
                    other => {
                        issues.push(expected("object", Some(other)));
                        None
                    }
                })
                .collect();
            (issues.len() == before).then_some(read)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// A draft's fields, in the schema's order: `id` (optional, and only where `with_id`), `name`,
/// `command`, and `description` (`.default("")`).
fn draft_fields(
    fields: &Map<String, Value>,
    with_id: bool,
    issues: &mut Vec<String>,
) -> Option<Draft> {
    let before = issues.len();
    let id = match fields.get("id") {
        Some(Value::String(id)) if with_id => Some(id.clone()),
        Some(other) if with_id => {
            issues.push(expected("string", Some(other)));
            None
        }
        _ => None,
    };
    let name = string(fields, "name", issues);
    let command = string(fields, "command", issues);
    let description = match fields.get("description") {
        None => Some(String::new()),
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match (name, command, description) {
        (Some(name), Some(command), Some(description)) if issues.len() == before => Some(Draft {
            id,
            name,
            command,
            description,
        }),
        _ => None,
    }
}

fn save_payload(payload: Option<&Value>) -> Result<Draft, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    draft_fields(fields, true, &mut issues).ok_or(issues)
}

fn id_payload(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    string(fields, "id", &mut issues).ok_or(issues)
}

fn tick_payload(payload: Option<&Value>) -> Result<Tick, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let agent_id = string(fields, "agentId", &mut issues);
    let cli_tool_id = string(fields, "cliToolId", &mut issues);
    let attached = boolean(fields, "attached", &mut issues);
    match (agent_id, cli_tool_id, attached) {
        (Some(agent_id), Some(cli_tool_id), Some(attached)) => Ok(Tick {
            agent_id,
            cli_tool_id,
            attached,
        }),
        _ => Err(issues),
    }
}

fn assign_payload(payload: Option<&Value>) -> Result<Assignment, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let add = objects(fields, "add", &mut issues, |fields, issues| {
        draft_fields(fields, false, issues)
    });
    let agents = objects(fields, "agents", &mut issues, |fields, issues| {
        let agent_id = string(fields, "agentId", issues);
        let give = strings(fields, "give", issues);
        let take = strings(fields, "take", issues);
        match (agent_id, give, take) {
            (Some(agent_id), Some(give), Some(take)) => Some(AgentTicks {
                agent_id,
                give,
                take,
            }),
            _ => None,
        }
    });
    match (add, agents) {
        (Some(add), Some(agents)) if issues.is_empty() => Ok(Assignment { add, agents }),
        _ => Err(issues),
    }
}

/// `z.object({ id: z.string(), enabled: z.boolean(), ...ACTING_AGENT })`, the door having taken
/// `actingAgentId` off.
fn switch_payload(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    flag_payload(payload, "enabled")
}

/// `z.object({ id: z.string(), locked: z.boolean() })`.
fn lock_payload(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    flag_payload(payload, "locked")
}

fn flag_payload(payload: Option<&Value>, flag: &str) -> Result<(String, bool), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string(fields, "id", &mut issues);
    let value = boolean(fields, flag, &mut issues);
    match (id, value) {
        (Some(id), Some(value)) => Ok((id, value)),
        _ => Err(issues),
    }
}

/// `AttachableKindSchema`.
const KINDS: [&str; 2] = ["mcpServer", "skill"];

pub(crate) struct Attachment {
    pub(crate) agent_id: String,
    pub(crate) server: bool,
    pub(crate) id: String,
    pub(crate) attached: bool,
}

/// `z.object({ agentId: z.string(), kind: AttachableKindSchema, id: z.string(), attached: z.boolean() })`.
fn attachment_payload(payload: Option<&Value>) -> Result<Attachment, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let agent_id = string(fields, "agentId", &mut issues);
    let kind = match fields.get("kind").and_then(Value::as_str) {
        Some(kind) if KINDS.contains(&kind) => Some(kind == "mcpServer"),
        _ => {
            let listed: Vec<String> = KINDS.iter().map(|kind| format!("\"{kind}\"")).collect();
            issues.push(format!(
                "Invalid option: expected one of {}",
                listed.join("|")
            ));
            None
        }
    };
    let id = string(fields, "id", &mut issues);
    let attached = boolean(fields, "attached", &mut issues);
    match (agent_id, kind, id, attached) {
        (Some(agent_id), Some(server), Some(id), Some(attached)) => Ok(Attachment {
            agent_id,
            server,
            id,
            attached,
        }),
        _ => Err(issues),
    }
}

// ── `readCliToolDraft` and `cliToolCommandProblem` ────────────────────

/// Whether JavaScript's `\s` matches `character`: the set `String.prototype.trim` strips.
fn is_js_space(character: char) -> bool {
    js_trim(character.encode_utf8(&mut [0; 4])).is_empty()
}

/// `cliToolCommandProblem`: one bare program name, or an absolute path to one.
fn command_problem(command: &str) -> Option<String> {
    if command.is_empty() {
        return Some("A command-line tool needs the command an agent types, like `gh`.".into());
    }
    if command.chars().any(is_js_space) {
        return Some(format!(
            "\"{command}\" has a space in it: enter only the program, like `gh`, not its arguments."
        ));
    }
    if command.chars().any(|c| c < '\u{20}' || c == '\u{7f}') {
        return Some("The command has a control character in it.".into());
    }
    let separator = |c: char| c == '/' || c == '\\';
    let mut leading = command.chars();
    let drive = matches!(
        (leading.next(), leading.next(), leading.next()),
        (Some(letter), Some(':'), Some(slash)) if letter.is_ascii_alphabetic() && separator(slash)
    );
    let absolute = command.starts_with('/') || drive;
    if !absolute && command.contains(separator) {
        return Some(format!(
            "\"{command}\" is a relative path: enter the program's name, like `gh`, or its absolute path."
        ));
    }
    None
}

/// `readCliToolDraft`: the trimmed name, command and description, or every sentence saying why not.
fn read_draft(draft: &Draft) -> Result<(String, String, String), Vec<String>> {
    let name = js_trim(&draft.name);
    let command = js_trim(&draft.command);
    let description = js_trim(&draft.description);
    let mut problems = Vec::new();
    if name.is_empty() {
        problems.push("A command-line tool needs a name.".to_owned());
    } else if js::length(name) > NAME_MAX {
        problems.push(format!("A name can be at most {NAME_MAX} characters."));
    }
    if let Some(problem) = command_problem(command) {
        problems.push(problem);
    }
    if js::length(description) > DESCRIPTION_MAX {
        problems.push(format!(
            "A description can be at most {DESCRIPTION_MAX} characters."
        ));
    }
    if problems.is_empty() {
        Ok((name.to_owned(), command.to_owned(), description.to_owned()))
    } else {
        Err(problems)
    }
}

// ── The rows ───────────────────────────────────────────────────────

/// A `cli_tools` row as SQLite holds it, read where `toCliTool` reads it.
#[derive(Clone)]
struct Tool {
    id: Sql,
    name: Sql,
    command: Sql,
    description: Sql,
    archived_at: Sql,
    created_at: Sql,
    updated_at: Sql,
}

/// `getCliTool` (by `id`) or `getCliToolByCommand` (by `command`): the first row, if any.
fn tool_by(
    transaction: &Transaction<'_>,
    column: &str,
    value: &str,
) -> rusqlite::Result<Option<Tool>> {
    transaction
        .query_row(
            &format!(
                "SELECT id, name, command, description, archived_at, created_at, updated_at \
                 FROM cli_tools WHERE {column} = ?1"
            ),
            [value],
            |row| {
                Ok(Tool {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    command: row.get(2)?,
                    description: row.get(3)?,
                    archived_at: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            },
        )
        .optional()
}

/// What `getAgent` gives these writes: the name and `deleted_at`, once drizzle has read the row
/// (its `config` is JSON, and a row whose JSON does not parse throws there as here).
struct Agent {
    name: Sql,
    deleted_at: Sql,
}

fn agent_by(transaction: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Agent>> {
    let row = transaction
        .query_row(
            "SELECT name, deleted_at, config FROM agents WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, Sql>(0)?,
                    row.get::<_, Sql>(1)?,
                    row.get::<_, Sql>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((name, deleted_at, config)) = row else {
        return Ok(None);
    };
    let parsed = match &config {
        Sql::Text(text) => serde_json::from_str::<Value>(text).map(drop),
        Sql::Blob(bytes) => serde_json::from_slice::<Value>(bytes).map(drop),
        Sql::Null | Sql::Integer(_) | Sql::Real(_) => Ok(()),
    };
    parsed.map_err(|error| failure(format!("agents.config: {error}")))?;
    Ok(Some(Agent { name, deleted_at }))
}

/// A row the TypeScript could not have read either, as an error that rolls the write back.
pub(crate) fn failure(message: String) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(message.into())
}

/// `${value}` of a column as better-sqlite3 hands it over.
fn interpolated(value: &Sql) -> String {
    match value {
        Sql::Null => "null".into(),
        Sql::Integer(integer) => integer.to_string(),
        Sql::Real(real) => js::number(*real).to_string(),
        Sql::Text(text) => text.clone(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `z.string()` of a column.
fn text(value: &Sql, column: &str) -> Result<String, String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        other => Err(format!("{column} is {other:?}, not a string")),
    }
}

/// `z.number()` of a column: better-sqlite3's number, a text SQLite kept as text refused.
fn number(value: &Sql, column: &str) -> Result<Value, String> {
    match value {
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(integer) => Ok(js::number(*integer as f64)),
        Sql::Real(real) if real.is_finite() => Ok(js::number(*real)),
        other => Err(format!("{column} is {other:?}, not a number")),
    }
}

/// `CliToolSchema` of a row, as the response schema takes it.
fn tool_view(tool: &Tool) -> Result<Value, String> {
    Ok(json!({
        "id": text(&tool.id, "cli_tools.id")?,
        "name": text(&tool.name, "cli_tools.name")?,
        "command": text(&tool.command, "cli_tools.command")?,
        "description": text(&tool.description, "cli_tools.description")?,
        "archivedAt": match &tool.archived_at {
            Sql::Null => Value::Null,
            other => number(other, "cli_tools.archived_at")?,
        },
        "createdAt": number(&tool.created_at, "cli_tools.created_at")?,
        "updatedAt": number(&tool.updated_at, "cli_tools.updated_at")?,
    }))
}

fn ids_view(ids: &[Sql]) -> Result<Vec<String>, String> {
    ids.iter().map(|id| text(id, "cli_tools.id")).collect()
}

// ── The writes ─────────────────────────────────────────────────────

/// `saveCliTool`: the draft read, the row edited or added, or the sentences saying why not.
fn save_tool(
    transaction: &Transaction<'_>,
    draft: &Draft,
    now: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Result<Tool, Vec<String>>> {
    let (name, command, description) = match read_draft(draft) {
        Ok(read) => read,
        Err(problems) => return Ok(Err(problems)),
    };
    let existing = match &draft.id {
        None => None,
        Some(id) => match tool_by(transaction, "id", id)? {
            None => return Ok(Err(vec![NO_SUCH_TOOL.to_owned()])),
            found => found,
        },
    };
    if let Some(other) = tool_by(transaction, "command", &command)?
        && existing
            .as_ref()
            .is_none_or(|existing| existing.id != other.id)
    {
        let problem = if matches!(other.archived_at, Sql::Null) {
            format!(
                "\"{}\" already runs `{command}`.",
                interpolated(&other.name)
            )
        } else {
            format!(
                "An archived command-line tool, \"{}\", already runs `{command}`. Restore it instead.",
                interpolated(&other.name)
            )
        };
        return Ok(Err(vec![problem]));
    }
    let id = match existing {
        Some(existing) => {
            transaction.execute(
                "UPDATE cli_tools SET name = ?1, command = ?2, description = ?3, updated_at = ?4 \
                 WHERE id = ?5",
                (&name, &command, &description, now, &existing.id),
            )?;
            existing.id
        }
        None => {
            let id = Sql::Text(mint());
            transaction.execute(
                "INSERT INTO cli_tools (id, name, command, description, archived_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5)",
                (&id, &name, &command, &description, now),
            )?;
            id
        }
    };
    let saved = transaction.query_row(
        "SELECT id, name, command, description, archived_at, created_at, updated_at \
         FROM cli_tools WHERE id = ?1",
        [&id],
        |row| {
            Ok(Tool {
                id: row.get(0)?,
                name: row.get(1)?,
                command: row.get(2)?,
                description: row.get(3)?,
                archived_at: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        },
    )?;
    Ok(Ok(saved))
}

/// `archiveCliTool` (`archive`) or `restoreCliTool`: false for a row that is gone, and nothing
/// written for one already as asked.
fn set_archived(
    transaction: &Transaction<'_>,
    id: &str,
    archive: bool,
    now: i64,
) -> rusqlite::Result<bool> {
    let Some(existing) = tool_by(transaction, "id", id)? else {
        return Ok(false);
    };
    let archived = !matches!(existing.archived_at, Sql::Null);
    if archive && !archived {
        transaction.execute(
            "UPDATE cli_tools SET archived_at = ?1, updated_at = ?1 WHERE id = ?2",
            (now, id),
        )?;
    }
    if !archive && archived {
        transaction.execute(
            "UPDATE cli_tools SET archived_at = NULL, updated_at = ?1 WHERE id = ?2",
            (now, id),
        )?;
    }
    Ok(true)
}

/// The tick itself: added once (`onConflictDoNothing`) or removed.
fn tick(
    transaction: &Transaction<'_>,
    agent_id: &str,
    tool_id: &Sql,
    attached: bool,
    now: i64,
) -> rusqlite::Result<()> {
    if attached {
        transaction.execute(
            "INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT DO NOTHING",
            (agent_id, tool_id, now),
        )?;
    } else {
        transaction.execute(
            "DELETE FROM agent_cli_tools WHERE agent_id = ?1 AND cli_tool_id = ?2",
            (agent_id, tool_id),
        )?;
    }
    Ok(())
}

/// `getAgentCliTools`: the agent's CLIs, in catalogue order (by name, then command), archived ones
/// included.
fn attached_ids(transaction: &Transaction<'_>, agent_id: &str) -> rusqlite::Result<Vec<Sql>> {
    let mut attached = transaction
        .prepare_cached("SELECT cli_tool_id FROM agent_cli_tools WHERE agent_id = ?1")?;
    let attached: Vec<Sql> = attached
        .query_map([agent_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut order =
        transaction.prepare_cached("SELECT id FROM cli_tools ORDER BY name ASC, command ASC")?;
    let order: Vec<Sql> = order
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(order
        .into_iter()
        .filter(|id| attached.contains(id))
        .collect())
}

/// `setAgentCliTool`: the agent's CLIs after the tick, or the sentence saying why there was none.
fn set_tick(
    transaction: &Transaction<'_>,
    input: &Tick,
    now: i64,
) -> rusqlite::Result<Result<Vec<Sql>, &'static str>> {
    if agent_by(transaction, &input.agent_id)?.is_none() {
        return Ok(Err(NO_SUCH_AGENT));
    }
    let tool_id = Sql::Text(input.cli_tool_id.clone());
    if input.attached && tool_by(transaction, "id", &input.cli_tool_id)?.is_none() {
        return Ok(Err(NO_SUCH_TOOL));
    }
    tick(transaction, &input.agent_id, &tool_id, input.attached, now)?;
    Ok(Ok(attached_ids(transaction, &input.agent_id)?))
}

/// What an assignment wrote: the rows added, and each tick as `(agent, tool, attached)`.
type Assigned = (Vec<Tool>, Vec<(String, Sql, bool)>);

/// `assignCliTools`: all or nothing. A refused row rolls back everything before it (a savepoint
/// inside the write's transaction) and answers the sentence naming it.
fn assign_tools(
    transaction: &Transaction<'_>,
    assignment: &Assignment,
    now: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Result<Assigned, String>> {
    transaction.execute_batch("SAVEPOINT assign")?;
    let assigned = assign_in(transaction, assignment, now, mint)?;
    if assigned.is_err() {
        transaction.execute_batch("ROLLBACK TO assign")?;
    }
    transaction.execute_batch("RELEASE assign")?;
    Ok(assigned)
}

fn assign_in(
    transaction: &Transaction<'_>,
    assignment: &Assignment,
    now: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Result<Assigned, String>> {
    let mut added: Vec<Tool> = Vec::new();
    let mut by_command: HashMap<String, Tool> = HashMap::new();
    for entry in &assignment.add {
        let draft = Draft {
            id: None,
            name: entry.name.clone(),
            command: entry.command.clone(),
            description: entry.description.clone(),
        };
        match save_tool(transaction, &draft, now, mint)? {
            Err(problems) => {
                return Ok(Err(format!(
                    "Adding “{}” (`{}`) was refused: {}",
                    js_trim(&entry.name),
                    js_trim(&entry.command),
                    problems.join(" ")
                )));
            }
            Ok(tool) => {
                by_command.insert(interpolated(&tool.command), tool.clone());
                added.push(tool);
            }
        }
    }

    let mut ticks = Vec::new();
    for entry in &assignment.agents {
        let agent = agent_by(transaction, &entry.agent_id)?;
        let agent_name = match &agent {
            Some(agent) => interpolated(&agent.name),
            None => format!("the agent {}", entry.agent_id),
        };
        let rows = entry
            .give
            .iter()
            .map(|cli| (cli, true))
            .chain(entry.take.iter().map(|cli| (cli, false)));
        for (cli, attached) in rows {
            let tool = match by_command.get(js_trim(cli)) {
                Some(tool) => Some(tool.clone()),
                None => tool_by(transaction, "id", cli)?,
            };
            let what = match &tool {
                None => format!("“{cli}”"),
                Some(tool) => format!(
                    "“{}” (`{}`)",
                    interpolated(&tool.name),
                    interpolated(&tool.command)
                ),
            };
            let row = if attached {
                format!("Giving {agent_name} {what}")
            } else {
                format!("Taking {what} away from {agent_name}")
            };
            if agent
                .as_ref()
                .is_none_or(|agent| !matches!(agent.deleted_at, Sql::Null))
            {
                return Ok(Err(format!(
                    "{row} was refused: that agent no longer exists."
                )));
            }
            let Some(tool) = tool else {
                return Ok(Err(format!(
                    "{row} was refused: that command-line tool no longer exists."
                )));
            };
            if attached && !matches!(tool.archived_at, Sql::Null) {
                return Ok(Err(format!(
                    "{row} was refused: it is archived. Restore it on the Agent tools screen first."
                )));
            }
            // `setAgentCliTool`, whose own checks the ones above have already passed.
            tick(transaction, &entry.agent_id, &tool.id, attached, now)?;
            ticks.push((entry.agent_id.clone(), tool.id.clone(), attached));
        }
    }
    Ok(Ok((added, ticks)))
}

// ── Skills (`db/repos/skillsRepo.ts`) ───────────────────────────────

/// A column drizzle reads as `{ mode: "json" }`: `JSON.parse` of what better-sqlite3 hands over,
/// a text that does not parse thrown, as here.
pub(crate) fn parsed(value: &Sql, column: &str) -> rusqlite::Result<Value> {
    let parsed = match value {
        Sql::Null => Ok(Value::Null),
        Sql::Integer(integer) => Ok(Value::from(*integer)),
        Sql::Real(real) => Ok(js::number(*real)),
        Sql::Text(text) => serde_json::from_str::<Value>(text),
        Sql::Blob(bytes) => serde_json::from_slice::<Value>(bytes),
    };
    parsed.map_err(|error| failure(format!("{column}: {error}")))
}

/// `toFiles`: the entries that are `{ path, content }` with both strings, and nothing else.
fn to_files(value: &Value) -> Vec<Value> {
    let Value::Array(entries) = value else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| match (entry.get("path"), entry.get("content")) {
            (Some(Value::String(path)), Some(Value::String(content))) if entry.is_object() => {
                Some(json!({ "path": path, "content": content }))
            }
            _ => None,
        })
        .collect()
}

/// A `skills` row as `toSkill` reads it: the columns as better-sqlite3 hands them over, `files`
/// parsed and narrowed, and the two switches and the lock as drizzle's booleans.
struct SkillRow {
    id: Sql,
    slug: Sql,
    name: Sql,
    description: Sql,
    body: Sql,
    files: Vec<Value>,
    disable_model_invocation: bool,
    enabled: bool,
    scope: Sql,
    scope_id: Sql,
    created_at: Sql,
    updated_at: Sql,
    archived_at: Sql,
    created_by: Sql,
    locked: bool,
}

/// `getSkill`.
fn skill_by(
    transaction: &rusqlite::Connection,
    id: impl rusqlite::ToSql,
) -> rusqlite::Result<Option<SkillRow>> {
    skill_where(transaction, "id", id)
}

/// `getSkillBySlug`, or `getSkill`: the first row whose `column` is `value`.
fn skill_where(
    transaction: &rusqlite::Connection,
    column: &str,
    value: impl rusqlite::ToSql,
) -> rusqlite::Result<Option<SkillRow>> {
    let row = transaction
        .query_row(
            &format!(
                "SELECT id, slug, name, description, body, files, disable_model_invocation, enabled, \
                 scope, scope_id, created_at, updated_at, archived_at, created_by, locked \
                 FROM skills WHERE {column} = ?1 LIMIT 1"
            ),
            [value],
            |row| {
                Ok((
                    SkillRow {
                        id: row.get(0)?,
                        slug: row.get(1)?,
                        name: row.get(2)?,
                        description: row.get(3)?,
                        body: row.get(4)?,
                        files: Vec::new(),
                        disable_model_invocation: js::drizzle_bool(row.get_ref(6)?),
                        enabled: js::drizzle_bool(row.get_ref(7)?),
                        scope: row.get(8)?,
                        scope_id: row.get(9)?,
                        created_at: row.get(10)?,
                        updated_at: row.get(11)?,
                        archived_at: row.get(12)?,
                        created_by: row.get(13)?,
                        locked: js::drizzle_bool(row.get_ref(14)?),
                    },
                    row.get::<_, Sql>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((mut skill, files)) = row else {
        return Ok(None);
    };
    skill.files = to_files(&parsed(&files, "skills.files")?);
    Ok(Some(skill))
}

/// `toScope`, as `SkillScopeSchema` then reads it: a scoped row needs a non-empty id, and a kind
/// this build does not know reads as a project scope with none, which the schema refuses.
fn scope_view(skill: &SkillRow) -> Result<Value, String> {
    let kind = match &skill.scope {
        Sql::Text(kind) if kind == "global" => return Ok(json!({ "kind": "global" })),
        Sql::Text(kind) if kind == "workspace" => "workspace",
        _ => "project",
    };
    let known = matches!(&skill.scope, Sql::Text(scope) if scope == kind);
    let id = match &skill.scope_id {
        Sql::Text(id) if known && !id.is_empty() => id.clone(),
        other => return Err(format!("skills.scope_id is {other:?} for a {kind} scope")),
    };
    Ok(if kind == "workspace" {
        json!({ "kind": "workspace", "workspaceId": id })
    } else {
        json!({ "kind": "project", "projectId": id })
    })
}

/// `SkillSchema` of a row, as the response schema takes it.
fn skill_view(skill: &SkillRow) -> Result<Value, String> {
    Ok(json!({
        "id": text(&skill.id, "skills.id")?,
        "slug": text(&skill.slug, "skills.slug")?,
        "name": text(&skill.name, "skills.name")?,
        "description": text(&skill.description, "skills.description")?,
        "body": text(&skill.body, "skills.body")?,
        "files": skill.files,
        "disableModelInvocation": skill.disable_model_invocation,
        "enabled": skill.enabled,
        "scope": scope_view(skill)?,
        "createdAt": number(&skill.created_at, "skills.created_at")?,
        "updatedAt": number(&skill.updated_at, "skills.updated_at")?,
        "archivedAt": match &skill.archived_at {
            Sql::Null => Value::Null,
            other => number(other, "skills.archived_at")?,
        },
        "createdBy": if matches!(&skill.created_by, Sql::Text(by) if by == "agent") { "agent" } else { "person" },
        "locked": skill.locked,
    }))
}

/// `{ skill, problem }`, the answer of `skills:setEnabled` and `skills:setLocked`, or `None`
/// where the skill fails `SkillSchema`.
fn skill_answer(written: Result<SkillRow, &'static str>) -> Option<Value> {
    match written {
        Ok(skill) => skill_view(&skill)
            .ok()
            .map(|skill| json!({ "skill": skill, "problem": null })),
        Err(problem) => Some(json!({ "skill": null, "problem": problem })),
    }
}

/// The one column a write that is not a save changes.
enum Change {
    Enabled(bool),
    Archived(i64),
    Locked(bool),
}

/// `writeSkill`, for the person: the row's column changed, stamped, and the version saying so
/// filed (`appendVersion`), or the sentence saying the skill is gone. A lock refuses only an
/// author who is not a person (`lockRefusal`), and every write here is the person's.
fn write_skill(
    transaction: &Transaction<'_>,
    id: &str,
    action: &str,
    change: Change,
    at: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Result<SkillRow, &'static str>> {
    if skill_by(transaction, id)?.is_none() {
        return Ok(Err(NO_SUCH_SKILL));
    }
    let (column, value) = match change {
        Change::Enabled(enabled) => ("enabled", Sql::Integer(i64::from(enabled))),
        Change::Archived(at) => ("archived_at", Sql::Integer(at)),
        Change::Locked(locked) => ("locked", Sql::Integer(i64::from(locked))),
    };
    transaction.execute(
        &format!(
            "UPDATE skills SET {column} = ?1, updated_at = ?2, local_changed_at = ?2 WHERE id = ?3"
        ),
        (&value, at, id),
    )?;
    let Some(skill) = skill_by(transaction, id)? else {
        return Err(failure(format!("the skill {id} went in its own write")));
    };
    append_version(transaction, &skill, action, PERSON, at, mint)?;
    Ok(Ok(skill))
}

/// Who filed a version: `author_kind` and `author_id` (`authorIdOf`).
type Author<'a> = (&'a str, Option<&'a str>);

/// A person: no id beside its kind.
const PERSON: Author<'static> = ("person", None);

/// `appendVersion`: the skill as it stands after a write, and who made it, filed under a fresh id.
fn append_version(
    transaction: &Transaction<'_>,
    skill: &SkillRow,
    action: &str,
    (author_kind, author_id): Author<'_>,
    at: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, \
         author_id, restored_from, report, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, ?9)",
        (
            mint(),
            &skill.id,
            action,
            &skill.description,
            &skill.body,
            js_stringify(&Value::Array(skill.files.clone())),
            author_kind,
            author_id,
            at,
        ),
    )?;
    Ok(())
}

// ── Attachments (`db/repos/agentAttachmentsRepo.ts`) ──────────────────

/// What a tick did: refused with a sentence before writing anything, or written, with the
/// agent's attachments after it as `(servers, skills)` — or what `getAgentAttachments` threw
/// once the tick was written, which the TypeScript's statements, each its own, had already kept.
pub(crate) enum Ticked {
    Refused(&'static str),
    Done(Result<(Vec<Sql>, Vec<Sql>), String>),
}

/// `getMcpServer`'s question: whether the row is there, once drizzle has parsed its JSON columns.
fn server_exists(transaction: &rusqlite::Connection, id: &str) -> rusqlite::Result<bool> {
    let row = transaction
        .query_row(
            "SELECT args, headers, env_names, connector FROM mcp_servers WHERE id = ?1",
            [id],
            |row| {
                Ok([
                    row.get::<_, Sql>(0)?,
                    row.get::<_, Sql>(1)?,
                    row.get::<_, Sql>(2)?,
                    row.get::<_, Sql>(3)?,
                ])
            },
        )
        .optional()?;
    let Some(columns) = row else {
        return Ok(false);
    };
    for (value, column) in columns.iter().zip(SERVER_JSON) {
        parsed(value, column)?;
    }
    Ok(true)
}

/// `mcp_servers`' JSON columns, in the order [`server_exists`] and [`attachments`] read them.
const SERVER_JSON: [&str; 4] = [
    "mcp_servers.args",
    "mcp_servers.headers",
    "mcp_servers.env_names",
    "mcp_servers.connector",
];

/// `getAgentAttachments`: the ids attached, each in its catalogue's order (`listMcpServers(db,
/// true)` by name, `listSkills(db, true)` by slug), every row of both read as drizzle reads it.
fn attachments(
    transaction: &rusqlite::Connection,
    agent_id: &str,
) -> rusqlite::Result<(Vec<Sql>, Vec<Sql>)> {
    let mut servers = transaction.prepare_cached(
        "SELECT id, args, headers, env_names, connector FROM mcp_servers ORDER BY name ASC",
    )?;
    let servers: Vec<[Sql; 5]> = servers
        .query_map([], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ])
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut server_order = Vec::new();
    for [id, rest @ ..] in servers {
        for (value, column) in rest.iter().zip(SERVER_JSON) {
            parsed(value, column)?;
        }
        server_order.push(id);
    }
    let mut skills =
        transaction.prepare_cached("SELECT id, files FROM skills ORDER BY slug ASC")?;
    let skills: Vec<(Sql, Sql)> = skills
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut skill_order = Vec::new();
    for (id, files) in skills {
        parsed(&files, "skills.files")?;
        skill_order.push(id);
    }
    let attached = |sql: &str| -> rusqlite::Result<Vec<Sql>> {
        let mut statement = transaction.prepare_cached(sql)?;
        statement
            .query_map([agent_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()
    };
    let servers = attached("SELECT server_id FROM agent_mcp_servers WHERE agent_id = ?1")?;
    let skills = attached("SELECT skill_id FROM agent_skills WHERE agent_id = ?1")?;
    Ok((
        server_order
            .into_iter()
            .filter(|id| servers.contains(id))
            .collect(),
        skill_order
            .into_iter()
            .filter(|id| skills.contains(id))
            .collect(),
    ))
}

/// `setAgentAttachment`: both halves checked, the tick made once or removed, and the agent's row
/// stamped and its revision moved (EO-476).
pub(crate) fn set_attachment(
    transaction: &rusqlite::Connection,
    input: &Attachment,
    now: i64,
    stamped: i64,
) -> rusqlite::Result<Ticked> {
    if agent_by(transaction, &input.agent_id)?.is_none() {
        return Ok(Ticked::Refused(NO_SUCH_AGENT));
    }
    let (table, column) = if input.server {
        if input.attached && !server_exists(transaction, &input.id)? {
            return Ok(Ticked::Refused(NO_SUCH_SERVER));
        }
        ("agent_mcp_servers", "server_id")
    } else {
        if input.attached && skill_by(transaction, &input.id)?.is_none() {
            return Ok(Ticked::Refused(NO_SUCH_SKILL));
        }
        ("agent_skills", "skill_id")
    };
    if input.attached {
        transaction.execute(
            &format!(
                "INSERT INTO {table} (agent_id, {column}, created_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT DO NOTHING"
            ),
            (&input.agent_id, &input.id, now),
        )?;
    } else {
        transaction.execute(
            &format!("DELETE FROM {table} WHERE agent_id = ?1 AND {column} = ?2"),
            (&input.agent_id, &input.id),
        )?;
    }
    transaction.execute(
        "UPDATE agents SET updated_at = ?1, revision = revision + 1 WHERE id = ?2",
        (stamped, &input.agent_id),
    )?;
    Ok(Ticked::Done(
        attachments(transaction, &input.agent_id).map_err(|error| error.to_string()),
    ))
}

/// `z.array(z.string())` of ids.
fn texts(ids: &[Sql], column: &str) -> Result<Vec<String>, String> {
    ids.iter().map(|id| text(id, column)).collect()
}

// ── JavaScript's JSON ──────────────────────────────────────────────

/// `JSON.stringify(value)`, as drizzle writes a `{ mode: "json" }` column: an object's keys in
/// JavaScript's own order (array indices first, ascending, then the rest as they came), and each
/// number as `Number.prototype.toString` writes it.
pub(crate) fn js_stringify(value: &Value) -> String {
    let mut out = String::new();
    write_js(value, &mut out);
    out
}

fn write_js(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&js_number_text(number.as_f64().unwrap_or(f64::NAN))),
        Value::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_js(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (index, (key, item)) in js_keys(fields).into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                write_js(item, out);
            }
            out.push('}');
        }
    }
}

/// An object's own keys in the order JavaScript enumerates them.
pub(crate) fn js_keys(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index_of = |key: &str| -> Option<u32> {
        let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());
        if !canonical || !key.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        key.parse::<u32>().ok().filter(|index| *index < u32::MAX)
    };
    let mut indices: Vec<(u32, (&String, &Value))> = fields
        .iter()
        .filter_map(|(key, value)| index_of(key).map(|index| (index, (key, value))))
        .collect();
    indices.sort_by_key(|(index, _)| *index);
    let mut keys: Vec<(&String, &Value)> = indices.into_iter().map(|(_, pair)| pair).collect();
    keys.extend(fields.iter().filter(|(key, _)| index_of(key).is_none()));
    keys
}

/// `String(x)` of a number (`Number::toString`), and `null` where `JSON.stringify` writes one.
fn js_number_text(x: f64) -> String {
    if !x.is_finite() {
        return "null".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    // The shortest digits that read back as `x`, which is what JavaScript writes too.
    let written = format!("{:e}", x.abs());
    let (mantissa, exponent) = written.split_once('e').unwrap_or((written.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let k = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let n = exponent + 1;
    let sign = if x < 0.0 { "-" } else { "" };
    let zeros = |count: i64| "0".repeat(usize::try_from(count).unwrap_or(0));
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", zeros(n - k))
    } else if 0 < n && n <= 21 {
        let split = usize::try_from(n).unwrap_or(0);
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", zeros(-n))
    } else {
        let power = n - 1;
        let marker = if power >= 0 { "+" } else { "-" };
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{marker}{}", power.abs())
        } else {
            format!("{first}.{rest}e{marker}{}", power.abs())
        }
    };
    format!("{sign}{body}")
}

/// `${value}` of a JSON value.
pub(crate) fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => js_number_text(number.as_f64().unwrap_or(f64::NAN)),
        Value::Null => "null".into(),
        Value::Bool(flag) => flag.to_string(),
        other => other.to_string(),
    }
}

/// A column as JavaScript holds it once better-sqlite3 hands it over.
fn sql_json(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(integer) => js::number(*integer as f64),
        Sql::Real(real) => js::number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        Sql::Blob(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
    }
}

/// `a === b` of two columns.
fn js_same(a: &Sql, b: &Sql) -> bool {
    match (sql_json(a), sql_json(b)) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::String(_), Value::String(_)) => {
            matches!((a, b), (Sql::Text(a), Sql::Text(b)) if a == b)
        }
        (Value::Null, Value::Null) => true,
        _ => false,
    }
}

// ── Scopes (`toScope`, `scopeColumns`, `projectOfScope`) ─────────────

/// A skill's scope as the repository holds it once read (`toScope`): the id as stored, and `""`
/// where a scoped row has none or its kind is one this build does not know.
#[derive(Clone)]
enum Scope {
    Global,
    Project(Sql),
    Workspace(Sql),
}

impl Scope {
    /// `toScope(scope, scopeId)`.
    fn of(scope: &Sql, scope_id: &Sql) -> Self {
        let id = || match scope_id {
            Sql::Null => Sql::Text(String::new()),
            other => other.clone(),
        };
        match scope {
            Sql::Text(kind) if kind == "global" => Self::Global,
            Sql::Text(kind) if kind == "project" => Self::Project(id()),
            Sql::Text(kind) if kind == "workspace" => Self::Workspace(id()),
            _ => Self::Project(Sql::Text(String::new())),
        }
    }

    /// `scopeColumns`.
    fn columns(&self) -> (&'static str, Sql) {
        match self {
            Self::Global => ("global", Sql::Null),
            Self::Project(id) => ("project", id.clone()),
            Self::Workspace(id) => ("workspace", id.clone()),
        }
    }

    /// The scope as `JSON.stringify` compares it.
    fn json(&self) -> Value {
        match self {
            Self::Global => json!({ "kind": "global" }),
            Self::Project(id) => json!({ "kind": "project", "projectId": sql_json(id) }),
            Self::Workspace(id) => json!({ "kind": "workspace", "workspaceId": sql_json(id) }),
        }
    }
}

/// `projectColumnOf`: the project a skill's row already says it belongs to.
fn project_column_of(transaction: &Transaction<'_>, id: &Sql) -> rusqlite::Result<Sql> {
    Ok(transaction
        .query_row(
            "SELECT project_id FROM skills WHERE id = ?1 LIMIT 1",
            [id],
            |row| row.get::<_, Sql>(0),
        )
        .optional()?
        .unwrap_or(Sql::Null))
}

/// `projectOfScope`: the project a skill in this scope belongs to. A workspace this database does
/// not have keeps what the row says, where the row is in that same workspace.
fn project_of_scope(
    transaction: &Transaction<'_>,
    scope: &Scope,
    existing: Option<(&Scope, &Sql)>,
) -> rusqlite::Result<Sql> {
    match scope {
        Scope::Global => Ok(Sql::Null),
        Scope::Project(id) => Ok(id.clone()),
        Scope::Workspace(id) => {
            let workspace = transaction
                .query_row(
                    "SELECT project_id FROM workspaces WHERE id = ?1 LIMIT 1",
                    [id],
                    |row| row.get::<_, Sql>(0),
                )
                .optional()?;
            if let Some(project) = workspace {
                return Ok(project);
            }
            Ok(match existing {
                Some((Scope::Workspace(held), project)) if js_same(held, id) => project.clone(),
                _ => Sql::Null,
            })
        }
    }
}

// ── `skills:save` (`saveSkillCommand`, `saveSkill`, `readSkillDraft`) ─

/// `SkillDraftSchema`, the door having taken `actingAgentId` off.
struct SkillDraft {
    id: Option<String>,
    slug: Option<String>,
    name: String,
    description: String,
    body: String,
    files: Vec<(String, String)>,
    disable_model_invocation: Option<bool>,
    enabled: Option<bool>,
    scope: Option<Scope>,
}

/// `z.boolean().optional()`.
fn optional_boolean(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<bool>> {
    match fields.get(key) {
        None => Some(None),
        Some(Value::Bool(flag)) => Some(Some(*flag)),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    }
}

/// `z.array(SkillFileSchema)`, each `{ path, content }`.
fn skill_files(value: &Value, issues: &mut Vec<String>) -> Option<Vec<(String, String)>> {
    let Value::Array(entries) = value else {
        issues.push(expected("array", Some(value)));
        return None;
    };
    let before = issues.len();
    let mut files = Vec::new();
    for entry in entries {
        let Value::Object(file) = entry else {
            issues.push(expected("object", Some(entry)));
            continue;
        };
        let path = string(file, "path", issues);
        let content = string(file, "content", issues);
        if let (Some(path), Some(content)) = (path, content) {
            files.push((path, content));
        }
    }
    (issues.len() == before).then_some(files)
}

/// `SkillScopeSchema`: a discriminated union on `kind`, each id a non-empty string.
fn skill_scope(value: &Value, issues: &mut Vec<String>) -> Option<Scope> {
    let Value::Object(scope) = value else {
        issues.push(expected("object", Some(value)));
        return None;
    };
    let id = |key: &str, issues: &mut Vec<String>| match scope.get(key) {
        Some(Value::String(id)) if id.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        Some(Value::String(id)) => Some(Sql::Text(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match scope.get("kind").and_then(Value::as_str) {
        Some("global") => Some(Scope::Global),
        Some("project") => id("projectId", issues).map(Scope::Project),
        Some("workspace") => id("workspaceId", issues).map(Scope::Workspace),
        _ => {
            issues.push(
                "Invalid discriminator value. Expected 'global' | 'project' | 'workspace'".into(),
            );
            None
        }
    }
}

/// `SkillDraftSchema.extend({ ...ACTING_AGENT })`, in the schema's order.
fn skill_draft_payload(payload: Option<&Value>) -> Result<SkillDraft, Vec<String>> {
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
    let slug = match fields.get("slug") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(slug)) => Some(Some(slug.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let name = string(fields, "name", &mut issues);
    let description = string(fields, "description", &mut issues);
    let body = string(fields, "body", &mut issues);
    let files = match fields.get("files") {
        None => Some(Vec::new()),
        Some(value) => skill_files(value, &mut issues),
    };
    let disable_model_invocation = optional_boolean(fields, "disableModelInvocation", &mut issues);
    let enabled = optional_boolean(fields, "enabled", &mut issues);
    let scope = match fields.get("scope") {
        None => Some(None),
        Some(value) => skill_scope(value, &mut issues).map(Some),
    };
    match (
        id,
        slug,
        name,
        description,
        body,
        files,
        disable_model_invocation,
        enabled,
        scope,
    ) {
        (
            Some(id),
            Some(slug),
            Some(name),
            Some(description),
            Some(body),
            Some(files),
            Some(disable_model_invocation),
            Some(enabled),
            Some(scope),
        ) if issues.is_empty() => Ok(SkillDraft {
            id,
            slug,
            name,
            description,
            body,
            files,
            disable_model_invocation,
            enabled,
            scope,
        }),
        _ => Err(issues),
    }
}

/// `SKILL_SLUG_MAX_LENGTH`.
const SKILL_SLUG_MAX: usize = 64;
/// `FALLBACK_SKILL_SLUG`.
const FALLBACK_SLUG: &str = "skill";

/// `SKILL_SLUG_PATTERN`: `^[a-z0-9]+(?:-[a-z0-9]+)*$`.
fn is_skill_slug(text: &str) -> bool {
    !text.is_empty()
        && text.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// `trimHyphens`.
fn trim_hyphens(text: &str) -> &str {
    text.trim_matches('-')
}

/// `slugifySkillName`: accents decomposed and dropped, lowercased, every run of anything else one
/// hyphen, cut to the ceiling, and `skill` where nothing is left.
fn slugify_skill_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let without_accents: String = name
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect();
    let lowered = without_accents.to_lowercase();
    let mut collapsed = String::new();
    let mut in_run = false;
    for c in lowered.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            collapsed.push(c);
            in_run = false;
        } else if !in_run {
            collapsed.push('-');
            in_run = true;
        }
    }
    let collapsed = trim_hyphens(&collapsed);
    // ASCII by now, so a byte is a UTF-16 unit.
    let truncated = trim_hyphens(&collapsed[..collapsed.len().min(SKILL_SLUG_MAX)]);
    if truncated.is_empty() {
        FALLBACK_SLUG.into()
    } else {
        truncated.into()
    }
}

/// `allocateSkillSlugs([{ name }], taken)[0]`: the slug the name wants, or the first numbered one
/// that is free.
pub(crate) fn allocate_skill_slug(name: &str, taken: &[String]) -> String {
    let wanted = slugify_skill_name(name);
    if !taken.contains(&wanted) {
        return wanted;
    }
    let mut attempt = 2_u64;
    loop {
        let suffix = format!("-{attempt}");
        let cut = SKILL_SLUG_MAX
            .saturating_sub(suffix.len())
            .min(wanted.len());
        let stem = match trim_hyphens(&wanted[..cut]) {
            "" => FALLBACK_SLUG,
            stem => stem,
        };
        let candidate = format!("{stem}{suffix}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        attempt += 1;
    }
}

/// `SKILL_FILE_PATH_PATTERN`: `^[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)*$`.
fn is_skill_file_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
    })
}

/// `filePathProblems`.
fn file_path_problems(path: &str) -> Vec<String> {
    if path.is_empty() {
        return vec!["A supporting file needs a path.".into()];
    }
    let mut problems = Vec::new();
    if !is_skill_file_path(path) {
        problems.push(format!("\"{path}\" cannot be a supporting file's path: use a relative path in letters, digits, dots, hyphens, underscores and forward slashes."));
    }
    if path
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        problems.push(format!(
            "\"{path}\" has to stay inside the skill's own folder — no \".\" or \"..\" in it."
        ));
    }
    if path.to_lowercase() == "skill.md" {
        problems.push(format!("\"{path}\" is the skill's own file — its body is what goes there. Give the supporting file another name."));
    }
    problems
}

/// What `readSkillDraft` answers for a draft it takes.
struct ReadSkill {
    slug: Option<String>,
    name: String,
    description: String,
    body: String,
    files: Vec<(String, String)>,
}

/// `readSkillDraft`: every problem, or the draft trimmed.
fn read_skill_draft(draft: &SkillDraft) -> Result<ReadSkill, Vec<String>> {
    let mut problems = Vec::new();
    let name = js_trim(&draft.name);
    if name.is_empty() {
        problems.push("A skill needs a name.".to_owned());
    }
    let description = js_trim(&draft.description);
    if description.is_empty() {
        problems.push(
            "A skill needs a description — it is what the model reads to decide whether to use it."
                .to_owned(),
        );
    }
    if js_trim(&draft.body).is_empty() {
        problems.push(
            "A skill needs a body — it is what the model reads once it has picked the skill."
                .to_owned(),
        );
    }
    let asked = draft.slug.as_deref().map_or("", js_trim);
    let mut slug = None;
    if !asked.is_empty() {
        if js::length(asked) > SKILL_SLUG_MAX {
            problems.push(format!(
                "\"{asked}\" is too long for a slug — {SKILL_SLUG_MAX} characters at most."
            ));
        } else if !is_skill_slug(asked) {
            problems.push(format!("\"{asked}\" cannot be a slug: it is the only name a model can invoke, so use lowercase letters and digits with single hyphens between them — \"{}\", for instance.", slugify_skill_name(asked)));
        } else {
            slug = Some(asked.to_owned());
        }
    }
    let mut files = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (path, content) in &draft.files {
        let path = js_trim(path);
        let path_problems = file_path_problems(path);
        if !path_problems.is_empty() {
            problems.extend(path_problems);
            continue;
        }
        if seen.iter().any(|held| held == path) {
            problems.push(format!(
                "\"{path}\" is listed twice — one path holds one file."
            ));
            continue;
        }
        seen.push(path.to_owned());
        files.push((path.to_owned(), content.clone()));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(ReadSkill {
        slug,
        name: name.to_owned(),
        description: description.to_owned(),
        body: draft.body.clone(),
        files,
    })
}

fn files_json(files: &[(String, String)]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|(path, content)| json!({ "path": path, "content": content }))
            .collect(),
    )
}

/// `GIT_WORKTREE_KIND` and `FOLDER_KIND`, the two kinds whose config `parseWorkspaceConfig`
/// parses (and throws on).
const GIT_KIND: &str = "git-worktree";
const FOLDER_KIND: &str = "folder";

/// `missingScope`: the sentence for a project or workspace that is gone. `getWorkspace` parses
/// the row's config, which throws where the kind's schema refuses it, as this does.
fn missing_scope(
    transaction: &Transaction<'_>,
    scope: &Scope,
) -> rusqlite::Result<Option<&'static str>> {
    match scope {
        Scope::Global => Ok(None),
        Scope::Project(id) => {
            let found = transaction
                .query_row("SELECT 1 FROM projects WHERE id = ?1 LIMIT 1", [id], |_| {
                    Ok(())
                })
                .optional()?;
            Ok(found
                .is_none()
                .then_some("That project no longer exists — pick another scope for this skill."))
        }
        Scope::Workspace(id) => {
            let row = transaction
                .query_row(
                    "SELECT kind, config FROM workspaces WHERE id = ?1 LIMIT 1",
                    [id],
                    |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)),
                )
                .optional()?;
            let Some((kind, config)) = row else {
                return Ok(Some(
                    "That workspace no longer exists — pick another scope for this skill.",
                ));
            };
            let config = parsed(&config, "workspaces.config")?;
            let parses = match &kind {
                Sql::Text(kind) if kind == GIT_KIND => git_config_parses(&config),
                Sql::Text(kind) if kind == FOLDER_KIND => folder_config_parses(&config),
                _ => true,
            };
            if parses {
                Ok(None)
            } else {
                Err(failure("workspaces.config fails its kind's schema".into()))
            }
        }
    }
}

/// `GitWorkspaceConfigSchema.parse` succeeds.
fn git_config_parses(config: &Value) -> bool {
    let Some(config) = config.as_object() else {
        return false;
    };
    let field = |key: &str| config.get(key);
    let string = |key: &str| matches!(field(key), Some(Value::String(_)));
    let optional = |key: &str, accept: fn(&Value) -> bool| field(key).is_none_or(accept);
    let nullable_string = |value: &Value| value.is_null() || value.is_string();
    string("name")
        && string("repoPath")
        && optional("description", nullable_string)
        && optional("baseBranch", Value::is_string)
        && optional("testCommand", nullable_string)
        && optional("lintCommand", nullable_string)
        && optional("buildCommand", nullable_string)
        && optional("checkTimeoutMinutes", |value| {
            value
                .as_f64()
                .is_some_and(|minutes| minutes.fract() == 0.0 && (1.0..=120.0).contains(&minutes))
        })
        && optional("forgeOpenPr", Value::is_boolean)
        && optional("forgeKind", |value| {
            matches!(value, Value::Null)
                || matches!(value, Value::String(kind) if kind == "github" || kind == "gitlab")
        })
        && optional("forgeRemote", Value::is_string)
        && optional("forgeDraft", Value::is_boolean)
        && optional("forgeTemplatePath", nullable_string)
        && optional("forgeReviewers", |value| {
            value
                .as_array()
                .is_some_and(|reviewers| reviewers.iter().all(Value::is_string))
        })
        && optional("extraWritablePaths", |value| {
            value.as_array().is_some_and(|paths| {
                paths.iter().all(|path| {
                    path.as_str().is_some_and(|path| {
                        let path = js_trim(path);
                        let bytes = path.as_bytes();
                        let drive = bytes.len() >= 3
                            && bytes[0].is_ascii_alphabetic()
                            && bytes[1] == b':'
                            && (bytes[2] == b'\\' || bytes[2] == b'/');
                        !path.is_empty()
                            && (path.starts_with('/') || drive || path.starts_with("\\\\"))
                    })
                })
            })
        })
}

/// `FolderWorkspaceConfigSchema.parse` succeeds.
fn folder_config_parses(config: &Value) -> bool {
    let Some(config) = config.as_object() else {
        return false;
    };
    matches!(config.get("path"), Some(Value::String(_)))
        && config.get("perItemSubfolder").is_none_or(Value::is_boolean)
}

/// Every slug the catalogue has spent (`listSkills(db, true)`), each row read as `toSkill` reads it.
fn taken_slugs(transaction: &Transaction<'_>) -> rusqlite::Result<Vec<String>> {
    let mut statement =
        transaction.prepare_cached("SELECT slug, files FROM skills ORDER BY slug ASC")?;
    let rows: Vec<(Sql, Sql)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut taken = Vec::new();
    for (slug, files) in rows {
        parsed(&files, "skills.files")?;
        if let Sql::Text(slug) = slug {
            taken.push(slug);
        }
    }
    Ok(taken)
}

/// `saveSkillCommand` up to the release: the scope asked about, then `saveSkill` for the person —
/// the row edited or added and its version filed — or the sentence(s) saying why not.
fn save_skill(
    transaction: &Transaction<'_>,
    draft: &SkillDraft,
    now: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Result<SkillRow, String>> {
    if let Some(scope) = &draft.scope
        && let Some(problem) = missing_scope(transaction, scope)?
    {
        return Ok(Err(problem.into()));
    }
    let read = match read_skill_draft(draft) {
        Ok(read) => read,
        Err(problems) => return Ok(Err(problems.join("\n"))),
    };
    let existing = match &draft.id {
        None => None,
        Some(id) => match skill_by(transaction, id)? {
            None => return Ok(Err(format!("No skill {id}."))),
            found => found,
        },
    };
    let slug = if let Some(asked) = &read.slug {
        if let Some(holder) = skill_where(transaction, "slug", asked)?
            && existing
                .as_ref()
                .is_none_or(|existing| !js_same(&holder.id, &existing.id))
        {
            return Ok(Err(format!(
                "Another skill already uses the slug \"{asked}\"."
            )));
        }
        Sql::Text(asked.clone())
    } else if let Some(existing) = &existing {
        existing.slug.clone()
    } else {
        Sql::Text(allocate_skill_slug(&read.name, &taken_slugs(transaction)?))
    };
    let held = existing
        .as_ref()
        .map(|existing| Scope::of(&existing.scope, &existing.scope_id));
    let scope = draft
        .scope
        .clone()
        .or_else(|| held.clone())
        .unwrap_or(Scope::Global);
    let held_project = match &existing {
        Some(existing) => Some(project_column_of(transaction, &existing.id)?),
        None => None,
    };
    let project = project_of_scope(
        transaction,
        &scope,
        held.as_ref().zip(held_project.as_ref()),
    )?;
    let disable_model_invocation = draft
        .disable_model_invocation
        .or(existing
            .as_ref()
            .map(|existing| existing.disable_model_invocation))
        .unwrap_or(false);
    let enabled = draft
        .enabled
        .or(existing.as_ref().map(|existing| existing.enabled))
        .unwrap_or(true);
    let (scope_column, scope_id) = scope.columns();
    let files = js_stringify(&files_json(&read.files));
    let (id, action) = match &existing {
        Some(existing) => {
            transaction.execute(
                "UPDATE skills SET slug = ?1, name = ?2, description = ?3, body = ?4, files = ?5, \
                 disable_model_invocation = ?6, enabled = ?7, scope = ?8, scope_id = ?9, \
                 project_id = ?10, updated_at = ?11, local_changed_at = ?11 WHERE id = ?12",
                rusqlite::params![
                    slug,
                    read.name,
                    read.description,
                    read.body,
                    files,
                    disable_model_invocation,
                    enabled,
                    scope_column,
                    scope_id,
                    project,
                    now,
                    existing.id,
                ],
            )?;
            (existing.id.clone(), "edit")
        }
        None => {
            let id = Sql::Text(mint());
            transaction.execute(
                "INSERT INTO skills (id, slug, name, description, body, files, \
                 disable_model_invocation, enabled, scope, scope_id, project_id, created_at, \
                 updated_at, local_changed_at, archived_at, created_by, locked) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?12, NULL, 'person', 0)",
                rusqlite::params![
                    id,
                    slug,
                    read.name,
                    read.description,
                    read.body,
                    files,
                    disable_model_invocation,
                    enabled,
                    scope_column,
                    scope_id,
                    project,
                    now,
                ],
            )?;
            (id, "create")
        }
    };
    let Some(skill) = skill_by(transaction, &id)? else {
        return Err(failure("the skill went in its own write".into()));
    };
    append_version(transaction, &skill, action, PERSON, now, mint)?;
    Ok(Ok(skill))
}

/// `saveSkillCommand`: the save, then (saved) every held copy it may have freed a slug for.
fn save_skill_command(writer: &Writer, draft: SkillDraft) -> Written {
    let now = writer.now();
    let saved =
        writer.write(|transaction| save_skill(transaction, &draft, now, &|| writer.new_id()))?;
    if saved.is_ok() {
        release_held_copies(writer)?;
    }
    writer.push("config:changed", json!({}));
    Ok(match saved {
        Ok(skill) => skill_view(&skill)
            .ok()
            .map(|skill| json!({ "saved": true, "skill": skill, "problem": null })),
        Err(problem) => Some(json!({ "saved": false, "skill": null, "problem": problem })),
    })
}

// ── Held copies (`releaseHeldSkillCopies`, `upsertReplicaSkill`) ──────

/// One version a copy carries, as `SkillVersionSchema` reads it.
struct CarriedVersion {
    id: String,
    skill_id: String,
    action: String,
    description: String,
    body: String,
    files: Vec<(String, String)>,
    author_kind: String,
    author_id: Option<String>,
    restored_from: Option<String>,
    report: Option<Value>,
    created_at: f64,
}

/// A copy from the record, as `SkillCopySchema` reads it.
pub(crate) struct SkillCopy {
    id: String,
    slug: String,
    name: String,
    description: String,
    body: String,
    files: Vec<(String, String)>,
    disable_model_invocation: bool,
    enabled: bool,
    scope: Scope,
    created_at: f64,
    updated_at: f64,
    archived_at: Option<f64>,
    created_by: &'static str,
    locked: bool,
    versions: Vec<CarriedVersion>,
}

fn copy_text(fields: &Map<String, Value>, key: &str) -> Option<String> {
    fields.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn copy_number(fields: &Map<String, Value>, key: &str) -> Option<f64> {
    fields.get(key).and_then(Value::as_f64)
}

fn copy_nullable_text(fields: &Map<String, Value>, key: &str) -> Option<Option<String>> {
    match fields.get(key)? {
        Value::Null => Some(None),
        Value::String(text) => Some(Some(text.clone())),
        _ => None,
    }
}

fn copy_files(value: Option<&Value>) -> Option<Vec<(String, String)>> {
    value?
        .as_array()?
        .iter()
        .map(|file| {
            let file = file.as_object()?;
            Some((copy_text(file, "path")?, copy_text(file, "content")?))
        })
        .collect()
}

/// `SkillScopeSchema.default(GLOBAL)`.
fn copy_scope(value: Option<&Value>) -> Option<Scope> {
    let Some(value) = value else {
        return Some(Scope::Global);
    };
    let mut issues = Vec::new();
    skill_scope(value, &mut issues)
}

/// `SkillVersionReportSchema`, in the schema's order.
pub(crate) fn copy_report(value: &Value) -> Option<Value> {
    let report = value.as_object()?;
    match report.get("kind")?.as_str()? {
        "consolidation" => {
            let evidence: Vec<Value> = report
                .get("evidence")?
                .as_array()?
                .iter()
                .map(|entry| {
                    let entry = entry.as_object()?;
                    Some(json!({
                        "entryId": copy_text(entry, "entryId")?,
                        "body": copy_nullable_text(entry, "body")?,
                        "itemKey": copy_nullable_text(entry, "itemKey")?,
                    }))
                })
                .collect::<Option<_>>()?;
            let item_keys: Vec<String> = report
                .get("itemKeys")?
                .as_array()?
                .iter()
                .map(|key| key.as_str().map(str::to_owned))
                .collect::<Option<_>>()?;
            Some(json!({
                "kind": "consolidation",
                "evidence": evidence,
                "itemKeys": item_keys,
                "diff": copy_nullable_text(report, "diff")?,
            }))
        }
        "unused" => {
            let runs = report.get("runsWithoutLoad")?.as_f64()?;
            (runs.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&runs))
                .then(|| json!({ "kind": "unused", "runsWithoutLoad": js::number(runs) }))
        }
        _ => None,
    }
}

/// `SkillVersionActionSchema`.
const VERSION_ACTIONS: [&str; 9] = [
    "create", "edit", "enable", "disable", "archive", "restore", "lock", "unlock", "sync",
];

/// `SkillVersionSchema`.
fn copy_version(value: &Value) -> Option<CarriedVersion> {
    let version = value.as_object()?;
    let action = copy_text(version, "action")?;
    if !VERSION_ACTIONS.contains(&action.as_str()) {
        return None;
    }
    let author = version.get("author")?.as_object()?;
    let author_kind = copy_text(author, "kind")?;
    let author_id = match author_kind.as_str() {
        "person" | "record" | "eo" => None,
        "run" => Some(copy_text(author, "runId")?),
        "consolidation" => Some(copy_text(author, "consolidationId")?),
        "agent" => Some(copy_text(author, "agentId")?),
        _ => return None,
    };
    let report = match version.get("report")? {
        Value::Null => None,
        report => Some(copy_report(report)?),
    };
    Some(CarriedVersion {
        id: copy_text(version, "id")?,
        skill_id: copy_text(version, "skillId")?,
        action,
        description: copy_text(version, "description")?,
        body: copy_text(version, "body")?,
        files: copy_files(version.get("files"))?,
        author_kind,
        author_id,
        restored_from: copy_nullable_text(version, "restoredFrom")?,
        report,
        created_at: copy_number(version, "createdAt")?,
    })
}

/// `SkillCopySchema.safeParse(copy)`: the copy, or `None` where it fails.
pub(crate) fn skill_copy(value: &Value) -> Option<SkillCopy> {
    let copy = value.as_object()?;
    let created_by = match copy.get("createdBy") {
        None => "person",
        Some(Value::String(by)) if by == "person" => "person",
        Some(Value::String(by)) if by == "agent" => "agent",
        Some(_) => return None,
    };
    let locked = match copy.get("locked") {
        None => false,
        Some(Value::Bool(locked)) => *locked,
        Some(_) => return None,
    };
    let archived_at = match copy.get("archivedAt")? {
        Value::Null => None,
        value => Some(value.as_f64()?),
    };
    let versions = match copy.get("versions") {
        None => Vec::new(),
        Some(value) => value
            .as_array()?
            .iter()
            .map(copy_version)
            .collect::<Option<_>>()?,
    };
    Some(SkillCopy {
        id: copy_text(copy, "id")?,
        slug: copy_text(copy, "slug")?,
        name: copy_text(copy, "name")?,
        description: copy_text(copy, "description")?,
        body: copy_text(copy, "body")?,
        files: copy_files(copy.get("files"))?,
        disable_model_invocation: copy.get("disableModelInvocation")?.as_bool()?,
        enabled: copy.get("enabled")?.as_bool()?,
        scope: copy_scope(copy.get("scope"))?,
        created_at: copy_number(copy, "createdAt")?,
        updated_at: copy_number(copy, "updatedAt")?,
        archived_at,
        created_by,
        locked,
        versions,
    })
}

impl CarriedVersion {
    /// The version as `SkillVersionSchema` hands it on.
    fn json(&self) -> Value {
        let mut author = Map::new();
        author.insert("kind".into(), json!(self.author_kind));
        let key = match self.author_kind.as_str() {
            "run" => Some("runId"),
            "consolidation" => Some("consolidationId"),
            "agent" => Some("agentId"),
            _ => None,
        };
        if let (Some(key), Some(id)) = (key, &self.author_id) {
            author.insert(key.into(), json!(id));
        }
        json!({
            "id": self.id,
            "skillId": self.skill_id,
            "action": self.action,
            "description": self.description,
            "body": self.body,
            "files": files_json(&self.files),
            "author": author,
            "restoredFrom": self.restored_from,
            "report": self.report,
            "createdAt": js::number(self.created_at),
        })
    }
}

impl SkillCopy {
    /// The copy as `SkillCopySchema.safeParse` hands it on: what the release writes, so a held
    /// copy's unknown keys are left behind as the TypeScript's parse leaves them.
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "slug": self.slug,
            "name": self.name,
            "description": self.description,
            "body": self.body,
            "files": files_json(&self.files),
            "disableModelInvocation": self.disable_model_invocation,
            "enabled": self.enabled,
            "scope": self.scope.json(),
            "createdAt": js::number(self.created_at),
            "updatedAt": js::number(self.updated_at),
            "archivedAt": self.archived_at.map_or(Value::Null, js::number),
            "createdBy": self.created_by,
            "locked": self.locked,
            "versions": self.versions.iter().map(CarriedVersion::json).collect::<Vec<_>>(),
        })
    }
}

/// `listHeldSkillCopies`: every held copy, oldest first, each read through `SkillCopySchema` and
/// one that fails it passed over — with the project the record gave it.
fn held_copies(transaction: &Transaction<'_>) -> rusqlite::Result<Vec<(SkillCopy, Sql)>> {
    let mut statement = transaction.prepare_cached(
        "SELECT copy, project_id FROM held_skill_copies ORDER BY held_at ASC, skill_id ASC",
    )?;
    let rows: Vec<(Sql, Sql)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut held = Vec::new();
    for (copy, project) in rows {
        if let Some(copy) = skill_copy(&parsed(&copy, "held_skill_copies.copy")?) {
            held.push((copy, project));
        }
    }
    Ok(held)
}

/// `releaseHeldSkillCopies`: each held copy the lock no longer keeps out written, each in a
/// transaction of its own as `upsertReplicaSkill` writes it — by the core's one writer of a copy
/// (`record/replica_catalogues.rs`'s `upsert_replica_skill_in`, F1b). A copy a lock still keeps
/// out stays held: the sentence it is refused with is the drain's to tell, not this press's.
fn release_held_copies(writer: &Writer) -> Result<(), String> {
    let held = writer.write(held_copies)?;
    for (copy, project) in held {
        let now = writer.now();
        let copy = copy.json();
        let project = sql_json(&project);
        let project = (!project.is_null()).then_some(&project);
        let _kept_out = writer.write(|transaction| {
            crate::core::record::replica_catalogues::upsert_replica_skill_in(
                writer,
                transaction,
                &copy,
                project,
                now,
            )
        })?;
    }
    Ok(())
}

// ── Role actions (`ipc/roleActionCommands.ts`, `actionDefinitionsRepo.ts`) ─

/// `RoleActionSaveSchema`: a draft, or with `results` left out a learning review setting alone.
struct RoleActionSave {
    role: String,
    action: String,
    description: String,
    /// `(key, label, meaning)`, each defaulted to `""`.
    results: Option<Vec<(String, String, String)>>,
    fields: Map<String, Value>,
    learning_review: Option<bool>,
}

/// `z.string().default("")`.
fn defaulted_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        None => Some(String::new()),
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

fn role_action_payload(payload: Option<&Value>) -> Result<RoleActionSave, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let role = string(fields, "role", &mut issues);
    let action = string(fields, "action", &mut issues);
    let description = defaulted_string(fields, "description", &mut issues);
    let results = match fields.get("results") {
        None => Some(None),
        Some(Value::Array(entries)) => {
            let before = issues.len();
            let mut results = Vec::new();
            for entry in entries {
                let Value::Object(result) = entry else {
                    issues.push(expected("object", Some(entry)));
                    continue;
                };
                let key = string(result, "key", &mut issues);
                let label = defaulted_string(result, "label", &mut issues);
                let meaning = defaulted_string(result, "meaning", &mut issues);
                if let (Some(key), Some(label), Some(meaning)) = (key, label, meaning) {
                    results.push((key, label, meaning));
                }
            }
            (issues.len() == before).then_some(Some(results))
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let definition_fields = match fields.get("fields") {
        None => Some(Map::new()),
        Some(Value::Object(definition)) => Some(definition.clone()),
        other => {
            issues.push(expected("record", other));
            None
        }
    };
    let learning_review = optional_boolean(fields, "learningReview", &mut issues);
    match (
        role,
        action,
        description,
        results,
        definition_fields,
        learning_review,
    ) {
        (
            Some(role),
            Some(action),
            Some(description),
            Some(results),
            Some(definition_fields),
            Some(learning_review),
        ) if issues.is_empty() => Ok(RoleActionSave {
            role,
            action,
            description,
            results,
            fields: definition_fields,
            learning_review,
        }),
        _ => Err(issues),
    }
}

/// `z.object({ role: z.string(), action: z.string() })`.
fn role_action_key_payload(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let role = string(fields, "role", &mut issues);
    let action = string(fields, "action", &mut issues);
    match (role, action) {
        (Some(role), Some(action)) => Ok((role, action)),
        _ => Err(issues),
    }
}

/// `ACTION_KEY_PATTERN`: `^[a-z0-9_]+$`.
fn is_action_key(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `UNDISPATCHED_ACTIONS`.
const UNDISPATCHED: [&str; 5] = ["respond", "interpret", "assist", "scenario", "clarify"];
/// `RESERVED_ANSWER_FIELDS`.
const RESERVED_FIELDS: [&str; 2] = ["result", "summary"];
/// The types a JSON Schema's `type` may name.
const SCHEMA_TYPES: [&str; 7] = [
    "string", "number", "integer", "boolean", "array", "object", "null",
];

/// A `type` keyword ajv takes: one type, or a list of distinct ones.
fn schema_type(value: &Value) -> bool {
    match value {
        Value::String(kind) => SCHEMA_TYPES.contains(&kind.as_str()),
        Value::Array(kinds) => {
            !kinds.is_empty()
                && kinds.iter().enumerate().all(|(at, kind)| {
                    kind.as_str()
                        .is_some_and(|kind| SCHEMA_TYPES.contains(&kind))
                        && !kinds[..at].contains(kind)
                })
        }
        _ => false,
    }
}

/// A list of distinct names (`required`).
fn distinct_names(value: &Value) -> bool {
    value.as_array().is_some_and(|names| {
        names
            .iter()
            .enumerate()
            .all(|(at, name)| name.is_string() && !names[..at].contains(name))
    })
}

/// A whole number of at least zero.
fn count_keyword(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number >= 0.0 && number.fract() == 0.0)
}

/// One property's schema, in the grammar of plain keywords ajv certainly compiles (strict mode
/// off, so an `x-` annotation is ignored). Anything outside it — a `pattern`, a `format`, a `$ref`
/// — is the backend's to compile.
fn plain_schema(value: &Value) -> bool {
    let Some(schema) = value.as_object() else {
        return value.is_boolean();
    };
    schema
        .iter()
        .all(|(keyword, value)| match keyword.as_str() {
            "type" => schema_type(value),
            "description" | "title" => value.is_string(),
            "enum" => value.as_array().is_some_and(|values| {
                !values.is_empty()
                    && values
                        .iter()
                        .enumerate()
                        .all(|(at, entry)| !values[..at].contains(entry))
            }),
            "items" | "additionalProperties" => plain_schema(value),
            "properties" => value
                .as_object()
                .is_some_and(|properties| properties.values().all(plain_schema)),
            "required" => distinct_names(value),
            "minLength" | "maxLength" | "minItems" | "maxItems" | "minProperties"
            | "maxProperties" => count_keyword(value),
            "minimum" | "maximum" => value.is_number(),
            "default" => true,
            "examples" => value.is_array(),
            other => other.starts_with("x-"),
        })
}

/// The keywords a definition's `fields` (an object's schema) may hold at its root, and still
/// certainly compile.
fn plain_root_keyword(keyword: &str, value: &Value) -> bool {
    match keyword {
        "properties" => value
            .as_object()
            .is_some_and(|properties| properties.values().all(plain_schema)),
        "description" | "title" => value.is_string(),
        "additionalProperties" => plain_schema(value),
        "minProperties" | "maxProperties" => count_keyword(value),
        other => other.starts_with("x-"),
    }
}

/// Whether `jsonSchemaOutputSchema(fields)` certainly compiles: the `fieldProblems` check a save
/// makes with ajv. Where this cannot vouch for it, the request is the backend's.
fn fields_compile_surely(fields: &Map<String, Value>) -> bool {
    fields
        .iter()
        .all(|(keyword, value)| match keyword.as_str() {
            "type" => schema_type(value),
            "required" => distinct_names(value),
            other => plain_root_keyword(other, value),
        })
}

/// Whether `compiledSchemaFor` certainly compiles a stored definition's answer document
/// (`actionAnswerDocument`): its keys and its `required` distinct, and every field plain.
fn answer_compiles_surely(results: &[Value], fields: &Map<String, Value>) -> bool {
    let keys: Vec<&Value> = results.iter().map(|result| &result["key"]).collect();
    if keys
        .iter()
        .enumerate()
        .any(|(at, key)| keys[..at].contains(key))
    {
        return false;
    }
    fields
        .iter()
        .all(|(keyword, value)| match keyword.as_str() {
            "$schema" => false,
            // `type` is the document's own, written last.
            "type" => true,
            // Ignored where it is not a list, and the reserved names left out.
            "required" => {
                let names: Vec<&str> = value
                    .as_array()
                    .map(|names| {
                        names
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|name| !RESERVED_FIELDS.contains(name))
                            .collect()
                    })
                    .unwrap_or_default();
                !names
                    .iter()
                    .enumerate()
                    .any(|(at, name)| names[..at].contains(name))
            }
            // Ignored where it is not an object.
            "properties" => value
                .as_object()
                .is_none_or(|properties| properties.values().all(plain_schema)),
            other => plain_root_keyword(other, value),
        })
}

/// `labelFromKey`: `gaps_found` as "Gaps found".
fn label_from_key(key: &str) -> String {
    let mut words = String::new();
    let mut in_run = false;
    for c in key.chars() {
        if c == '_' {
            if !in_run {
                words.push(' ');
            }
            in_run = true;
        } else {
            words.push(c);
            in_run = false;
        }
    }
    let words = js_trim(&words);
    if words.is_empty() {
        return key.to_owned();
    }
    let mut chars = words.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    format!("{first}{}", chars.as_str())
}

/// What `readActionDefinitionDraft` answers for a draft it takes.
struct ReadDefinition {
    role: String,
    action: String,
    description: String,
    results: Vec<Value>,
    fields: Map<String, Value>,
    learning_review: Option<bool>,
}

/// `fieldProblems`, short of ajv's own refusal, which [`fields_compile_surely`] rules out first.
fn field_problems(fields: &Map<String, Value>) -> Vec<String> {
    let mut problems = Vec::new();
    if fields
        .get("type")
        .is_some_and(|kind| kind.as_str() != Some("object"))
    {
        problems.push(
            "The fields must describe an object: \"type\" is either left out or \"object\"."
                .to_owned(),
        );
    }
    let properties = fields.get("properties");
    if properties.is_some_and(|properties| !properties.is_object()) {
        problems.push(
            "The fields' \"properties\" must be an object of field name to schema.".to_owned(),
        );
    }
    let required = fields.get("required");
    let required_names: Option<Vec<&str>> = required.and_then(|required| {
        required
            .as_array()
            .and_then(|names| names.iter().map(Value::as_str).collect())
    });
    if required.is_some() && required_names.is_none() {
        problems.push("The fields' \"required\" must be a list of field names.".to_owned());
    }
    let mut named: Vec<&str> = properties
        .and_then(Value::as_object)
        .map(|properties| properties.keys().map(String::as_str).collect())
        .unwrap_or_default();
    named.extend(required_names.unwrap_or_default());
    for reserved in RESERVED_FIELDS {
        if named.contains(&reserved) {
            problems.push(format!(
                "A field may not be named \"{reserved}\": every answer already has one, and EO writes it."
            ));
        }
    }
    problems
}

/// `readActionDefinitionDraft(draft, { shipsAction: installedRoleShips })`.
fn read_definition_draft(
    draft: &RoleActionSave,
    results: &[(String, String, String)],
) -> Result<ReadDefinition, Vec<String>> {
    let mut problems = Vec::new();
    let role = js_trim(&draft.role);
    if role.is_empty() {
        problems.push("A definition needs the role it is defined for.".to_owned());
    }
    if !is_action_key(&draft.action) {
        problems.push(format!(
            "The action \"{}\" must be lowercase letters, digits and underscores only.",
            draft.action
        ));
    }
    if UNDISPATCHED.contains(&draft.action.as_str()) {
        problems.push(format!(
            "The action \"{}\" cannot be defined: no pipeline step dispatches it, and EO reads its answer itself.",
            draft.action
        ));
    } else if !role.is_empty() && registry::role_ships_action(role, &draft.action) {
        problems.push(format!(
            "The {role} role's \"{}\" action cannot be redefined: it ships with the role, and the pack that ships it decides its shape.",
            draft.action
        ));
    }
    if results.is_empty() {
        problems.push(
            "An action needs at least one result: a run has to be able to say how it ended."
                .to_owned(),
        );
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut duplicated: Vec<&str> = Vec::new();
    for (key, _, _) in results {
        if !is_action_key(key) {
            problems.push(format!(
                "The result key \"{key}\" must be lowercase letters, digits and underscores only."
            ));
        }
        if seen.contains(&key.as_str()) && !duplicated.contains(&key.as_str()) {
            duplicated.push(key);
        }
        seen.push(key);
    }
    for key in duplicated {
        problems.push(format!(
            "The result key \"{key}\" is declared more than once; each key names one outcome."
        ));
    }
    problems.extend(field_problems(&draft.fields));
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(ReadDefinition {
        role: role.to_owned(),
        action: draft.action.clone(),
        description: js_trim(&draft.description).to_owned(),
        results: results
            .iter()
            .map(|(key, label, meaning)| {
                let label = js_trim(label);
                json!({
                    "key": key,
                    "label": if label.is_empty() { label_from_key(key) } else { label.to_owned() },
                    "meaning": js_trim(meaning),
                })
            })
            .collect(),
        fields: draft.fields.clone(),
        learning_review: draft.learning_review,
    })
}

/// An `action_definitions` row as `toDefinition` reads it.
struct DefinitionRow {
    id: Sql,
    role: Sql,
    action: Sql,
    description: Sql,
    results: Vec<Value>,
    fields: Map<String, Value>,
    created_at: Sql,
    updated_at: Sql,
}

/// `toResults`: `z.array(ActionResultSchema)`, or none.
pub(crate) fn to_results(value: &Value) -> Vec<Value> {
    let Some(results) = value.as_array() else {
        return Vec::new();
    };
    results
        .iter()
        .map(|result| {
            let result = result.as_object()?;
            Some(json!({
                "key": result.get("key")?.as_str()?,
                "label": result.get("label")?.as_str()?,
                "meaning": result.get("meaning")?.as_str()?,
            }))
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

const DEFINITION_COLUMNS: &str =
    "id, role, action, description, results, fields, created_at, updated_at";

fn definition_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(DefinitionRow, Sql, Sql)> {
    Ok((
        DefinitionRow {
            id: row.get(0)?,
            role: row.get(1)?,
            action: row.get(2)?,
            description: row.get(3)?,
            results: Vec::new(),
            fields: Map::new(),
            created_at: row.get(6)?,
            updated_at: row.get(7)?,
        },
        row.get(4)?,
        row.get(5)?,
    ))
}

fn read_definition(
    (mut definition, results, fields): (DefinitionRow, Sql, Sql),
) -> rusqlite::Result<DefinitionRow> {
    definition.results = to_results(&parsed(&results, "action_definitions.results")?);
    definition.fields = match parsed(&fields, "action_definitions.fields")? {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    Ok(definition)
}

/// `getActionDefinition`.
fn definition_by(
    transaction: &rusqlite::Connection,
    role: &str,
    action: &str,
) -> rusqlite::Result<Option<DefinitionRow>> {
    transaction
        .query_row(
            &format!(
                "SELECT {DEFINITION_COLUMNS} FROM action_definitions WHERE role = ?1 AND action = ?2 LIMIT 1"
            ),
            [role, action],
            definition_row,
        )
        .optional()?
        .map(read_definition)
        .transpose()
}

/// `ActionDefinitionSchema` of a definition, or `None` where the response schema refuses it.
fn definition_view(definition: &DefinitionRow) -> Option<Value> {
    Some(json!({
        "id": text(&definition.id, "action_definitions.id").ok()?,
        "role": text(&definition.role, "action_definitions.role").ok()?,
        "action": text(&definition.action, "action_definitions.action").ok()?,
        "description": text(&definition.description, "action_definitions.description").ok()?,
        "results": definition.results,
        "fields": definition.fields,
        "createdAt": number(&definition.created_at, "action_definitions.created_at").ok()?,
        "updatedAt": number(&definition.updated_at, "action_definitions.updated_at").ok()?,
    }))
}

/// `setActionLearningReview`: the pair's setting inserted or changed, its id minted by `mint`
/// (the writer's, so a replay mints the recording's) whether or not the row is new, as the
/// TypeScript's `uuidv7()` in the values is.
fn set_learning_review(
    transaction: &rusqlite::Connection,
    mint: &dyn Fn() -> String,
    role: &str,
    action: &str,
    learning_review: bool,
    now: i64,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO action_settings (id, role, action, learning_review, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (role, action) DO UPDATE SET \
         learning_review = excluded.learning_review, updated_at = excluded.updated_at",
        rusqlite::params![mint(), role, action, learning_review, now],
    )?;
    Ok(())
}

// ── A role's definitions as an import adopts them (W8 C6) ──────────────

/// What became of one definition a document carries (`adoptExportedActions`,
/// `adoptCarriedSchemas`, `actionDefinitionAdoption.ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Adoption {
    /// Written: this installation had no definition of the pair.
    Defined,
    /// This installation's own definition, the same as the document's.
    Same,
    /// This installation's own definition, kept although the document's differs.
    Kept,
    /// What `readActionDefinitionDraft` refused it for.
    Refused(Vec<String>),
}

/// One definition a document carries: `{ role, action, description, results, fields,
/// learningReview? }`.
pub(crate) struct Carried<'a> {
    pub role: &'a str,
    pub action: &'a str,
    pub description: &'a str,
    /// `(key, label, meaning)`.
    pub results: Vec<(String, String, String)>,
    pub fields: Map<String, Value>,
    pub learning_review: Option<bool>,
}

impl Carried<'_> {
    fn draft(&self) -> RoleActionSave {
        RoleActionSave {
            role: self.role.to_owned(),
            action: self.action.to_owned(),
            description: self.description.to_owned(),
            results: Some(self.results.clone()),
            fields: self.fields.clone(),
            learning_review: self.learning_review,
        }
    }

    /// Whether this installation can judge the definition without ajv: [`fields_compile_surely`].
    pub(crate) fn judged_here(&self) -> bool {
        fields_compile_surely(&self.fields)
    }

    /// `readActionDefinitionDraft(draft)`'s problems, none where it reads.
    pub(crate) fn problems(&self) -> Vec<String> {
        read_definition_draft(&self.draft(), &self.results)
            .err()
            .unwrap_or_default()
    }
}

/// `adoptExportedActions`' and `adoptCarriedSchemas`' one definition: written where this
/// installation has none of the pair (`saveActionDefinition`, its learning review with it), and
/// otherwise this installation's own kept, compared with the document's only where `compare`
/// (`adoptExportedActions` compares; `adoptCarriedSchemas` keeps whatever is there).
pub(crate) fn adopt_definition(
    connection: &rusqlite::Connection,
    mint: &dyn Fn() -> String,
    carried: &Carried<'_>,
    compare: bool,
    now: i64,
) -> rusqlite::Result<Adoption> {
    let draft = carried.draft();
    let read = match read_definition_draft(&draft, &carried.results) {
        Ok(read) => read,
        Err(problems) => return Ok(Adoption::Refused(problems)),
    };
    if let Some(existing) = definition_by(connection, &read.role, &read.action)? {
        if !compare {
            return Ok(Adoption::Kept);
        }
        let same = matches!(&existing.description, Sql::Text(text) if *text == read.description)
            && existing.results == read.results
            && existing.fields == read.fields;
        return Ok(if same { Adoption::Same } else { Adoption::Kept });
    }
    let results_text = js_stringify(&Value::Array(read.results.clone()));
    let fields_text = js_stringify(&Value::Object(read.fields.clone()));
    connection.execute(
        "INSERT INTO action_definitions (id, role, action, description, results, fields, \
         created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        rusqlite::params![
            mint(),
            read.role,
            read.action,
            read.description,
            results_text,
            fields_text,
            now
        ],
    )?;
    if let Some(learning_review) = read.learning_review {
        set_learning_review(
            connection,
            mint,
            &read.role,
            &read.action,
            learning_review,
            now,
        )?;
    }
    Ok(Adoption::Defined)
}

/// What `registryForProject(db, null)` reads that can throw: every definition's JSON columns,
/// and the installation's item types'.
fn registry_reads(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    let mut definitions =
        transaction.prepare_cached("SELECT results, fields FROM action_definitions")?;
    let rows: Vec<(Sql, Sql)> = definitions
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (results, fields) in rows {
        parsed(&results, "action_definitions.results")?;
        parsed(&fields, "action_definitions.fields")?;
    }
    let mut types = transaction.prepare_cached(
        "SELECT spec_shape, action_overrides FROM item_types WHERE project_id IS NULL",
    )?;
    let rows: Vec<(Sql, Sql)> = types
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (shape, overrides) in rows {
        parsed(&shape, "item_types.spec_shape")?;
        parsed(&overrides, "item_types.action_overrides")?;
    }
    Ok(())
}

/// The pair's own setting (`actionSettings`), where a person set one.
fn learning_review_setting(
    transaction: &Transaction<'_>,
    role: &str,
    action: &str,
) -> rusqlite::Result<Option<bool>> {
    transaction
        .query_row(
            "SELECT learning_review FROM action_settings WHERE role = ?1 AND action = ?2 LIMIT 1",
            [role, action],
            |row| Ok(js::drizzle_bool(row.get_ref(0)?)),
        )
        .optional()
}

/// Whether the role's own stored definition of the action is one `definedActions` keeps — rows
/// with results, an action a step dispatches, not a pack's own role on its own action — and, if
/// so, whether its answer document certainly compiles (`None` where only ajv can say).
fn own_definition_usable(
    transaction: &Transaction<'_>,
    role: &str,
    action: &str,
) -> rusqlite::Result<Option<bool>> {
    let Some(definition) = definition_by(transaction, role, action)? else {
        return Ok(Some(false));
    };
    if definition.results.is_empty()
        || UNDISPATCHED.contains(&action)
        || registry::role_ships_action(role, action)
    {
        return Ok(Some(false));
    }
    Ok(answer_compiles_surely(&definition.results, &definition.fields).then_some(true))
}

/// `saveActionDefinition(db, draft)` inside a publish's own transaction (W8 C4a: a `pipeline:save`
/// carrying definitions, EO-426): the problems it is refused for, or the row written and the
/// pair's learning review set. `None` where the draft is not one zod's parse leaves.
pub(crate) fn save_proposed_definition(
    connection: &rusqlite::Connection,
    ids: &dyn crate::core::ids::Ids,
    draft: &Value,
    now: i64,
) -> rusqlite::Result<Option<Result<(), Vec<String>>>> {
    let Some((save, results)) = proposed_draft(draft) else {
        return Ok(None);
    };
    let read = match read_definition_draft(&save, &results) {
        Ok(read) => read,
        Err(problems) => return Ok(Some(Err(problems))),
    };
    let results_text = js_stringify(&Value::Array(read.results.clone()));
    let fields_text = js_stringify(&Value::Object(read.fields.clone()));
    match definition_by(connection, &read.role, &read.action)? {
        Some(existing) => {
            connection.execute(
                "UPDATE action_definitions SET description = ?1, results = ?2, fields = ?3, \
                 updated_at = ?4 WHERE id = ?5",
                rusqlite::params![
                    read.description,
                    results_text,
                    fields_text,
                    now,
                    existing.id
                ],
            )?;
        }
        None => {
            connection.execute(
                "INSERT INTO action_definitions (id, role, action, description, results, fields, \
                 created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                rusqlite::params![
                    ids.new_id(),
                    read.role,
                    read.action,
                    read.description,
                    results_text,
                    fields_text,
                    now
                ],
            )?;
        }
    }
    if let Some(learning_review) = read.learning_review {
        set_learning_review(
            connection,
            &|| ids.new_id(),
            &read.role,
            &read.action,
            learning_review,
            now,
        )?;
    }
    Ok(Some(Ok(())))
}

/// `saveRoleActionCommand`.
fn save_role_action(writer: &Writer, payload: RoleActionSave) -> Handled {
    match &payload.results {
        None => save_learning_review_setting(writer, &payload),
        Some(results) => {
            // `fieldProblems` asks ajv whether the fields compile; where this cannot vouch that
            // they do, the backend's ajv answers.
            if !fields_compile_surely(&payload.fields) {
                return Handled::Back;
            }
            Handled::Written(save_definition(writer, &payload, results))
        }
    }
}

/// `saveActionDefinition`, then the learning review in force for the pair.
fn save_definition(
    writer: &Writer,
    payload: &RoleActionSave,
    results: &[(String, String, String)],
) -> Written {
    let now = writer.now();
    let saved = writer.write(|transaction| -> rusqlite::Result<Result<DefinitionRow, Vec<String>>> {
        let read = match read_definition_draft(payload, results) {
            Ok(read) => read,
            Err(problems) => return Ok(Err(problems)),
        };
        let results_text = js_stringify(&Value::Array(read.results.clone()));
        let fields_text = js_stringify(&Value::Object(read.fields.clone()));
        let definition = match definition_by(transaction, &read.role, &read.action)? {
            Some(existing) => {
                transaction.execute(
                    "UPDATE action_definitions SET description = ?1, results = ?2, fields = ?3, \
                     updated_at = ?4 WHERE id = ?5",
                    rusqlite::params![read.description, results_text, fields_text, now, existing.id],
                )?;
                DefinitionRow {
                    description: Sql::Text(read.description.clone()),
                    results: read.results.clone(),
                    fields: read.fields.clone(),
                    updated_at: Sql::Integer(now),
                    ..existing
                }
            }
            None => {
                let id = writer.new_id();
                transaction.execute(
                    "INSERT INTO action_definitions (id, role, action, description, results, fields, \
                     created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    rusqlite::params![
                        id,
                        read.role,
                        read.action,
                        read.description,
                        results_text,
                        fields_text,
                        now
                    ],
                )?;
                let Some(definition) = definition_by(transaction, &read.role, &read.action)? else {
                    return Err(failure("the definition went in its own write".into()));
                };
                definition
            }
        };
        if let Some(learning_review) = read.learning_review {
            set_learning_review(
                transaction,
                &|| writer.new_id(),
                &read.role,
                &read.action,
                learning_review,
                now,
            )?;
        }
        Ok(Ok(definition))
    })?;
    let definition = match saved {
        Ok(definition) => definition,
        Err(problems) => {
            writer.push("config:changed", json!({}));
            return Ok(Some(
                json!({ "saved": false, "definition": null, "problems": problems }),
            ));
        }
    };
    // `learningReviewInForce`: the pair's setting, else what its own definition — the one just
    // saved, which the registry keeps — says, which is on.
    let (role, action) = (
        interpolated(&definition.role),
        interpolated(&definition.action),
    );
    let in_force = writer.write(|transaction| {
        registry_reads(transaction)?;
        learning_review_setting(transaction, &role, &action)
    })?;
    writer.push("config:changed", json!({}));
    Ok(definition_view(&definition).map(|definition| {
        json!({
            "saved": true,
            "definition": definition,
            "problems": [],
            "learningReview": in_force.unwrap_or(true),
        })
    }))
}

/// `saveLearningReviewSetting`: the pair's setting and nothing else, refused for a pair nothing
/// makes an action of the role.
fn save_learning_review_setting(writer: &Writer, payload: &RoleActionSave) -> Handled {
    let role = js_trim(&payload.role).to_owned();
    let action = payload.action.clone();
    let mut problems = Vec::new();
    if role.is_empty() {
        problems.push("A setting needs the role it is set for.".to_owned());
    }
    if !is_action_key(&action) {
        problems.push(format!(
            "The action \"{action}\" must be lowercase letters, digits and underscores only."
        ));
    }
    if payload.learning_review.is_none() {
        problems.push("Send `results` to save a definition, or `learningReview` alone to change whether the action's runs get a learning review.".to_owned());
    }
    if !payload.description.is_empty() || !payload.fields.is_empty() {
        problems.push("A save without `results` changes `learningReview` alone: send the whole definition, results and all, to change its description or fields.".to_owned());
    }
    let now = writer.now();
    let written = writer.write(|transaction| -> rusqlite::Result<Option<Result<Option<DefinitionRow>, Vec<String>>>> {
        let mut problems = problems;
        if problems.is_empty() {
            registry_reads(transaction)?;
            // `actionFactsFor(registry, role, action)`: the role's own definition, else the pack's
            // action of that name, whichever role ships it.
            let defined = if registry::shipped_action(Some(&role), &action).is_some() {
                true
            } else {
                match own_definition_usable(transaction, &role, &action)? {
                    Some(usable) => usable,
                    None => return Ok(None),
                }
            };
            if !defined && !UNDISPATCHED.contains(&action.as_str()) {
                problems.push(format!("The {role} role has no \"{action}\" action: nothing defines it, and no pack ships one of that name. Define it first, with its results."));
            }
        }
        let Some(learning_review) = payload.learning_review.filter(|_| problems.is_empty()) else {
            return Ok(Some(Err(problems)));
        };
        set_learning_review(
            transaction,
            &|| writer.new_id(),
            &role,
            &action,
            learning_review,
            now,
        )?;
        Ok(Some(Ok(definition_by(transaction, &role, &action)?)))
    });
    let written = match written {
        Ok(None) => return Handled::Back,
        Ok(Some(written)) => written,
        Err(error) => return Handled::Written(Err(error)),
    };
    writer.push("config:changed", json!({}));
    Handled::Written(Ok(match written {
        Err(problems) => Some(json!({ "saved": false, "definition": null, "problems": problems })),
        Ok(definition) => {
            let view = match &definition {
                None => Some(Value::Null),
                Some(definition) => definition_view(definition),
            };
            view.map(|definition| {
                json!({
                    "saved": true,
                    "definition": definition,
                    "problems": [],
                    // The setting just written is the one in force.
                    "learningReview": payload.learning_review,
                })
            })
        }
    }))
}

/// `describeActionUse`.
fn describe_use(used: &Value) -> String {
    let step = js_text(&used["stepName"]);
    let pipeline = js_text(&used["pipelineName"]);
    match used.get("finishing") {
        None => format!("\"{step}\" ({pipeline})"),
        Some(finishing) => {
            let items = finishing["items"].as_f64().unwrap_or(f64::NAN);
            format!(
                "\"{step}\" ({pipeline} v{}, {} ticket{} still finishing on it)",
                js_text(&finishing["version"]),
                js_number_text(items),
                if items == 1.0 { "" } else { "s" }
            )
        }
    }
}

/// `actionUsedBy(db, role, action)`: `actionUses`' walk — every agent step of a live pipeline,
/// and of each older version unfinished work is on, keyed by its agent's kind and its entry
/// action — for the one pair. A step the current graph defines that way is said once.
pub(crate) fn action_used_by(
    connection: &rusqlite::Connection,
    role: &str,
    action: &str,
) -> Result<Vec<Value>, String> {
    use super::items;
    let mut agents: HashMap<String, String> = HashMap::new();
    for mut row in items::all(connection, "SELECT id, role, config FROM agents", &[])? {
        items::json_column(&row[2], "agents.config")?;
        agents.insert(
            items::text(items::take(&mut row, 0), "agents.id")?,
            items::text(items::take(&mut row, 1), "agents.role")?,
        );
    }
    let mut uses: Vec<Value> = Vec::new();
    let mut add = |step: &items::Step, pipeline_name: &str, finishing: Option<(Value, Value)>| {
        let kind = match (step.kind.as_str(), &step.agent_id) {
            ("agent", Some(agent)) => agents.get(agent),
            _ => None,
        };
        if kind.map(String::as_str) != Some(role) || step.entry_action.as_deref() != Some(action) {
            return;
        }
        if finishing.is_some()
            && uses
                .iter()
                .any(|used| used["stepId"] == step.id.as_str() && used.get("finishing").is_none())
        {
            return;
        }
        let mut used = json!({
            "pipelineId": step.pipeline_id,
            "pipelineName": pipeline_name,
            "stepId": step.id,
            "stepName": step.name,
        });
        if let (Some((version, count)), Value::Object(fields)) = (finishing, &mut used) {
            fields.insert(
                "finishing".into(),
                json!({ "version": version, "items": count }),
            );
        }
        uses.push(used);
    };
    let columns = super::pipelines::PIPELINE_JSON.join(", ");
    let pipelines = items::all(
        connection,
        &format!(
            "SELECT id, name, archived_at, {columns} FROM pipelines WHERE trial_at IS NULL ORDER BY position ASC, id ASC"
        ),
        &[],
    )?;
    for mut row in pipelines {
        for (index, column) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
            items::json_column(&row[3 + index], column)?;
        }
        if row[2] != Sql::Null {
            continue;
        }
        let id = items::text(items::take(&mut row, 0), "pipelines.id")?;
        let name = items::text(items::take(&mut row, 1), "pipelines.name")?;
        let steps = items::all(
            connection,
            &format!(
                "SELECT {} FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
                items::STEP_COLUMNS
            ),
            &[Sql::Text(id.clone())],
        )?;
        for step in steps {
            add(&items::live_step(step)?, &name, None);
        }
        for (number, steps, count) in super::knowledge::older_versions_in_use(connection, &id)? {
            for step in &steps {
                add(step, &name, Some((number.clone(), count.clone())));
            }
        }
    }
    Ok(uses)
}

/// What a delete did: refused before writing, or the row and its setting gone.
enum Deleted {
    Missing,
    Used(Vec<Value>),
    Done,
}

/// `deleteRoleActionCommand`.
fn delete_role_action(writer: &Writer, (role, action): (String, String)) -> Written {
    let deleted = writer.write(|transaction| -> rusqlite::Result<Deleted> {
        let Some(existing) = definition_by(transaction, &role, &action)? else {
            return Ok(Deleted::Missing);
        };
        let used = action_used_by(transaction, &role, &action).map_err(failure)?;
        if !used.is_empty() {
            return Ok(Deleted::Used(used));
        }
        transaction.execute(
            "DELETE FROM action_definitions WHERE id = ?1",
            [&existing.id],
        )?;
        transaction.execute(
            "DELETE FROM action_settings WHERE role = ?1 AND action = ?2",
            [&role, &action],
        )?;
        Ok(Deleted::Done)
    })?;
    writer.push("config:changed", json!({}));
    Ok(match deleted {
        Deleted::Missing => Some(json!({
            "deleted": false,
            "problem": format!("The {role} role defines no \"{action}\" action. A pack's own action is not a definition and cannot be deleted."),
            "usedBy": [],
        })),
        Deleted::Done => Some(json!({ "deleted": true, "problem": null, "usedBy": [] })),
        Deleted::Used(used) => {
            // `ActionUseSchema`: a version that is not a number fails the response.
            if used.iter().any(|used| {
                used.get("finishing")
                    .is_some_and(|finishing| !finishing["version"].is_number())
            }) {
                return Ok(None);
            }
            let current = used.iter().any(|used| used.get("finishing").is_none());
            let older = used.iter().any(|used| used.get("finishing").is_some());
            let mut next: Vec<&str> = Vec::new();
            if current {
                next.push("Give each step of a current pipeline another action, or remove it.");
            }
            if older {
                next.push("A ticket finishes on the pipeline version it entered on, so a step an older version defines can still be dispatched for the tickets bound to it and would then have no answer shape: that use clears when those tickets have finished or been archived, not by editing the pipeline.");
            }
            let named: Vec<String> = used.iter().map(describe_use).collect();
            Some(json!({
                "deleted": false,
                "problem": format!(
                    "The {role} role's \"{action}\" action is used by {}. {} Delete it then.",
                    named.join(", "),
                    next.join(" ")
                ),
                "usedBy": used,
            }))
        }
    })
}

// ── `agents:customise` (`customiseAgent`, `saveAgent`) ─────────────

/// The channel that reads the role prompts shipped on disk, registered with the backend's
/// prompts directory by [`register_prompted`].
pub const PROMPTED_CHANNELS: [&str; 1] = ["agents:customise"];

/// `agents:customise`, reading the role prompts from `prompts`: the directory the backend's
/// `promptsDir` is (`super::registry::development_prompts_dir` for the backend the shell starts).
pub fn register_prompted(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    prompts: PathBuf,
) -> Router {
    // Every read is made through the writer's connection, as the TypeScript's are.
    let _ = store;
    let prompts = Arc::new(prompts);
    router.with("agents:customise", move |request: Request| -> Answer {
        customise(Arc::clone(&writer), Arc::clone(&prompts), request)
    })
}

/// `POLICY_KEY`.
pub(crate) const POLICY_KEY: &str = "policy.published";
/// `eoToolName(MEMORY_NOTE_TOOL_NAME)`, and the bare name a list may hold instead.
const MEMORY_NOTE: &str = "memory_note";
const MEMORY_NOTE_TOOL: &str = "mcp__eo__memory_note";

/// `z.object({ agentId: z.string(), projectId: z.string() })`.
fn customise_payload(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let agent = string(fields, "agentId", &mut issues);
    let project = string(fields, "projectId", &mut issues);
    match (agent, project) {
        (Some(agent), Some(project)) => Ok((agent, project)),
        _ => Err(issues),
    }
}

/// The global agent being copied, as `getAgent` reads it.
struct SourceAgent {
    id: Sql,
    name: Sql,
    role: Sql,
    provider: Sql,
    model: Sql,
    instructions: Sql,
    config: Value,
    enabled: bool,
}

/// What `customiseAgent` decides before its transaction: a refusal, or the copy to make and the
/// project's current steps that will name it.
enum Plan {
    Refused(String),
    Copy {
        source: Box<SourceAgent>,
        project_id: Sql,
        project_name: Sql,
        repoint: Vec<Value>,
    },
}

/// `stepsInWords`.
pub(crate) fn steps_in_words(steps: &[Value]) -> String {
    let each: Vec<String> = steps
        .iter()
        .map(|step| {
            let version = match &step["version"] {
                Value::Null => String::new(),
                version => format!("'s v{}", js_text(version)),
            };
            format!(
                "\"{}\" on {}{version}",
                js_text(&step["stepName"]),
                js_text(&step["pipelineName"])
            )
        })
        .collect();
    match each.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `stepsNamingAgents`: every agent step of every pipeline but a trial's, archived ones included,
/// on the current graph and on every older version unfinished work still runs on, by the agent it
/// names, in the order the TypeScript lists them.
pub(crate) fn steps_naming_agents(
    connection: &rusqlite::Connection,
) -> Result<HashMap<String, Vec<Value>>, String> {
    use super::items;
    let columns = super::pipelines::PIPELINE_JSON.join(", ");
    let pipelines = items::all(
        connection,
        &format!(
            "SELECT id, name, {columns} FROM pipelines WHERE trial_at IS NULL ORDER BY position ASC, id ASC"
        ),
        &[],
    )?;
    let mut seen: Vec<String> = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for mut row in pipelines {
        for (index, column) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
            items::json_column(&row[2 + index], column)?;
        }
        let id = items::text(items::take(&mut row, 0), "pipelines.id")?;
        let name = items::text(items::take(&mut row, 1), "pipelines.name")?;
        if !names.contains_key(&id) {
            seen.push(id.clone());
        }
        names.insert(id, name);
    }
    let mut by_agent: HashMap<String, Vec<Value>> = HashMap::new();
    let mut add = |step: &items::Step, pipeline_id: &str, name: &str, version: Value| {
        if step.kind != "agent" {
            return;
        }
        let Some(agent) = &step.agent_id else {
            return;
        };
        by_agent.entry(agent.clone()).or_default().push(json!({
            "stepId": step.id,
            "stepName": step.name,
            "pipelineId": pipeline_id,
            "pipelineName": name,
            "version": version,
        }));
    };
    for pipeline_id in &seen {
        let name = names.get(pipeline_id).cloned().unwrap_or_default();
        let steps = items::all(
            connection,
            &format!(
                "SELECT {} FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
                items::STEP_COLUMNS
            ),
            &[Sql::Text(pipeline_id.clone())],
        )?;
        for step in steps {
            add(&items::live_step(step)?, pipeline_id, &name, Value::Null);
        }
        for (number, steps, _) in super::knowledge::older_versions_in_use(connection, pipeline_id)?
        {
            for step in &steps {
                add(step, pipeline_id, &name, number.clone());
            }
        }
    }
    Ok(by_agent)
}

/// `getPipeline(db, id)?.projectId`, its JSON columns parsed as drizzle reads the row.
fn pipeline_project(transaction: &Transaction<'_>, id: &str) -> Result<Option<Sql>, String> {
    use super::items;
    let columns = super::pipelines::PIPELINE_JSON.join(", ");
    let Some(row) = items::all(
        transaction,
        &format!("SELECT project_id, {columns} FROM pipelines WHERE id = ?1 LIMIT 1"),
        &[Sql::Text(id.into())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    for (index, column) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
        items::json_column(&row[1 + index], column)?;
    }
    Ok(Some(row[0].clone()))
}

/// `customiseAgent` up to its transaction.
fn plan_customise(
    transaction: &Transaction<'_>,
    agent_id: &str,
    project_id: &str,
) -> rusqlite::Result<Plan> {
    let row = transaction
        .query_row(
            "SELECT id, name, role, provider, model, instructions, config, enabled, archived_at, \
             deleted_at, project_id FROM agents WHERE id = ?1 LIMIT 1",
            [agent_id],
            |row| {
                (0..11)
                    .map(|index| row.get::<_, Sql>(index))
                    .collect::<rusqlite::Result<Vec<Sql>>>()
            },
        )
        .optional()?;
    let Some(row) = row else {
        return Ok(Plan::Refused(
            "EO has no agent with that id, so there is nothing to copy.".into(),
        ));
    };
    let config = parsed(&row[6], "agents.config")?;
    if row[9] != Sql::Null {
        return Ok(Plan::Refused(
            "EO has no agent with that id, so there is nothing to copy.".into(),
        ));
    }
    let name = interpolated(&row[1]);
    if row[8] != Sql::Null {
        return Ok(Plan::Refused(format!(
            "{name} is archived. Copy an agent that is still in use, or create a new one for the project."
        )));
    }
    if row[10] != Sql::Null {
        return Ok(Plan::Refused(format!(
            "{name} already belongs to a project. A project's own agent is changed by editing it; only a global agent is copied for a project."
        )));
    }
    let project = transaction
        .query_row(
            "SELECT id, name FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)),
        )
        .optional()?;
    let Some((project_id, project_name)) = project else {
        return Ok(Plan::Refused(
            "EO has no project with that id, so there is nothing to make this copy for.".into(),
        ));
    };
    let naming = steps_naming_agents(transaction).map_err(failure)?;
    let mut repoint = Vec::new();
    for step in naming
        .get(&interpolated(&row[0]))
        .cloned()
        .unwrap_or_default()
    {
        if !step["version"].is_null() {
            continue;
        }
        let pipeline =
            pipeline_project(transaction, &js_text(&step["pipelineId"])).map_err(failure)?;
        if pipeline.is_some_and(|pipeline| js_same(&pipeline, &project_id)) {
            repoint.push(step);
        }
    }
    let mut row = row.into_iter();
    let mut next = || row.next().unwrap_or(Sql::Null);
    let (id, name, role, provider, model, instructions) =
        (next(), next(), next(), next(), next(), next());
    let _config = next();
    let enabled = js::sql_to_number(rusqlite::types::ValueRef::from(&next())) == 1.0;
    Ok(Plan::Copy {
        source: Box::new(SourceAgent {
            id,
            name,
            role,
            provider,
            model,
            instructions,
            config,
            enabled,
        }),
        project_id,
        project_name,
        repoint,
    })
}

/// What `readPolicy` says of the backends an agent may be bound to: any (no policy, or one
/// `OrganisationPolicySchema` refuses, read as none), these, or — where the policy carries MCP
/// server definitions this cannot read — not known here.
pub(crate) enum Backends {
    Any,
    Only(Vec<String>),
    Unknown,
}

/// `readPolicy(db).allowedBackends`, as far as it decides a binding.
pub(crate) fn policy_backends(stored: Option<Value>) -> Backends {
    let Some(Value::Object(policy)) = stored else {
        return Backends::Any;
    };
    let strings = |value: &Value| {
        value.as_array().and_then(|names| {
            names
                .iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
    };
    let allowed = match policy.get("allowedBackends") {
        None | Some(Value::Null) => None,
        Some(value) => match strings(value) {
            Some(names) => Some(names),
            None => return Backends::Any,
        },
    };
    let budget = policy.get("perPersonDailyBudgetCents").is_none_or(|value| {
        value.is_null()
            || value.as_f64().is_some_and(|cents| {
                cents >= 0.0 && cents.fract() == 0.0 && cents <= 9_007_199_254_740_991.0
            })
    });
    let secrets = policy
        .get("secretNames")
        .is_none_or(|value| strings(value).is_some());
    let published_at = policy
        .get("publishedAt")
        .is_none_or(|value| value.is_null() || value.is_number());
    let published_by = policy
        .get("publishedBy")
        .is_none_or(|value| value.is_null() || value.is_string());
    let servers = match policy.get("mcpServers") {
        None => Some(true),
        Some(Value::Array(servers)) => Some(servers.is_empty())
            .filter(|empty| *empty)
            .or(Some(false)),
        Some(_) => None,
    };
    if !(budget && secrets && published_at && published_by) || servers.is_none() {
        return Backends::Any;
    }
    match allowed {
        None => Backends::Any,
        Some(_) if servers == Some(false) => Backends::Unknown,
        Some(names) => Backends::Only(names),
    }
}

/// `bindingRefusal`.
pub(crate) fn binding_refusal(provider: &str, allowed: &[String]) -> String {
    let quoted: Vec<String> = allowed.iter().map(|name| format!("\"{name}\"")).collect();
    let listed = match quoted.as_slice() {
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let alternatives = if allowed.is_empty() {
        "Your organisation allows no backend at all — ask your admin before staffing anything."
            .to_owned()
    } else {
        format!("Pick {listed}, or ask your admin to allow \"{provider}\".")
    };
    format!(
        "The \"{provider}\" backend is not allowed by your organisation, so this agent was not bound to it and nothing was saved. {alternatives}"
    )
}

/// `{ ...config }`: an object's own enumerable properties, which a string or a list has by index.
fn spread(config: &Value) -> Map<String, Value> {
    match config {
        Value::Object(fields) => js_keys(fields)
            .into_iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        Value::String(text) => text
            .encode_utf16()
            .enumerate()
            .map(|(index, unit)| {
                (
                    index.to_string(),
                    Value::String(String::from_utf16_lossy(&[unit])),
                )
            })
            .collect(),
        _ => Map::new(),
    }
}

/// `withMemoryNoteGrant`: the `memory_note` grant every new agent is given, appended to an
/// `allowedTools` list that lacks it, or a list of only it where there is none.
pub(crate) fn with_memory_note_grant(mut config: Map<String, Value>) -> Map<String, Value> {
    match config.get_mut("allowedTools") {
        None => {
            config.insert("allowedTools".into(), json!([MEMORY_NOTE_TOOL]));
        }
        Some(Value::Array(allowed)) => {
            let granted = allowed
                .iter()
                .any(|tool| tool == MEMORY_NOTE || tool == MEMORY_NOTE_TOOL);
            if !granted {
                allowed.push(json!(MEMORY_NOTE_TOOL));
            }
        }
        Some(_) => {}
    }
    config
}

/// `promptHash`: the SHA-256 of the trimmed text, in hex.
pub(crate) fn prompt_hash(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(js_trim(text).as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What the copy's transaction did.
enum Copied {
    /// The backend must answer: whether the policy allows the backend is not known here.
    Back,
    Refused(String),
    Done {
        id: String,
        changed: Vec<Value>,
    },
}

/// `customiseAgent`'s transaction: `saveAgent` creating the copy, its attachments ticked, and the
/// project's steps that named the original pointed at it; the copy's id is `mint`'s, the
/// writer's.
#[allow(clippy::too_many_arguments)]
fn copy_agent(
    transaction: &Transaction<'_>,
    source: &SourceAgent,
    project_id: &Sql,
    project_name: &Sql,
    repoint: &[Value],
    prompts: &std::path::Path,
    now: i64,
    mint: &dyn Fn() -> String,
) -> rusqlite::Result<Copied> {
    // `saveAgent`: the organisation's backends first.
    let allowed = match policy_backends(super::store::setting_in(transaction, POLICY_KEY)?) {
        Backends::Any => true,
        Backends::Only(names) => match &source.provider {
            Sql::Text(provider) => provider.is_empty() || names.contains(provider),
            _ => false,
        },
        Backends::Unknown if matches!(&source.provider, Sql::Text(provider) if provider.is_empty()) => {
            true
        }
        Backends::Unknown => return Ok(Copied::Back),
    };
    if !allowed {
        let names = match policy_backends(super::store::setting_in(transaction, POLICY_KEY)?) {
            Backends::Only(names) => names,
            _ => Vec::new(),
        };
        return Ok(Copied::Refused(binding_refusal(
            &interpolated(&source.provider),
            &names,
        )));
    }
    if matches!(&source.role, Sql::Text(role) if role == "system") {
        return Ok(Copied::Refused(
            "A system agent cannot belong to a project: the assistant is one agent with the same instructions for everyone, \
             so it is always global. Leave the project out, or give the project an agent in another role."
                .into(),
        ));
    }
    let project = transaction
        .query_row(
            "SELECT 1 FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |_| Ok(()),
        )
        .optional()?;
    if project.is_none() {
        return Ok(Copied::Refused(
            "EO has no project with that id, so there is nothing to scope this agent to.".into(),
        ));
    }
    let Sql::Text(instructions) = &source.instructions else {
        return Err(failure("agents.instructions is not text".into()));
    };
    let shipped = match &source.role {
        Sql::Text(role) => registry::load_role_prompt(prompts, role).map_err(failure)?,
        _ => None,
    };
    let provenance = shipped
        .filter(|shipped| js_trim(instructions) == shipped)
        .map(|shipped| prompt_hash(&shipped));
    let config = with_memory_note_grant(spread(&source.config));
    let id = mint();
    transaction.execute(
        "INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, \
         enabled, project_id, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            id,
            format!(
                "{} ({})",
                interpolated(&source.name),
                interpolated(project_name)
            ),
            source.role,
            source.provider,
            source.model,
            source.instructions,
            provenance,
            js_stringify(&Value::Object(config)),
            source.enabled,
            project_id,
            now,
        ],
    )?;
    let (servers, skills) = attachments(transaction, &interpolated(&source.id))?;
    let ticks = servers
        .iter()
        .map(|server| (true, server))
        .chain(skills.iter().map(|skill| (false, skill)));
    for (server, attached) in ticks {
        let tick = Attachment {
            agent_id: id.clone(),
            server,
            id: interpolated(attached),
            attached: true,
        };
        match set_attachment(transaction, &tick, now, now)? {
            Ticked::Refused(problem) => {
                return Ok(Copied::Refused(format!("{problem} Nothing was copied.")));
            }
            Ticked::Done(Err(error)) => return Err(failure(error)),
            Ticked::Done(Ok(_)) => {}
        }
    }
    for step in repoint {
        // `setStepAgent`: the step, and its pipeline stamped.
        let pipeline = transaction
            .query_row(
                "UPDATE pipeline_steps SET agent_id = ?1 WHERE id = ?2 RETURNING pipeline_id",
                [id.as_str(), js_text(&step["stepId"]).as_str()],
                |row| row.get::<_, Sql>(0),
            )
            .optional()?;
        if let Some(pipeline) = pipeline {
            transaction.execute(
                "UPDATE pipelines SET updated_at = ?1 WHERE id = ?2",
                rusqlite::params![now, pipeline],
            )?;
        }
    }
    Ok(Copied::Done {
        id,
        changed: repoint.to_vec(),
    })
}

/// `AgentDetailSchema` of the copy as `saveAgent` answers it, with the steps naming it now, or
/// `None` where the response schema refuses it.
pub(crate) fn copy_view(
    transaction: &Transaction<'_>,
    id: &str,
    prompts: &std::path::Path,
) -> rusqlite::Result<Option<Value>> {
    let row = transaction.query_row(
        "SELECT id, name, role, provider, model, enabled, archived_at, instructions, config, \
         project_id FROM agents WHERE id = ?1",
        [id],
        |row| {
            (0..10)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        },
    )?;
    let config = parsed(&row[8], "agents.config")?;
    let steps = steps_naming_agents(transaction)
        .map_err(failure)?
        .get(id)
        .cloned()
        .unwrap_or_default();
    let default_instructions = match &row[2] {
        Sql::Text(role) => registry::load_role_prompt(prompts, role).map_err(failure)?,
        _ => None,
    };
    let view = || -> Result<Value, String> {
        // `StepNamingAgentSchema.version`: a whole number above zero, or null.
        if !steps.iter().all(|step| {
            step["version"].is_null()
                || step["version"]
                    .as_f64()
                    .is_some_and(|version| version > 0.0 && version.fract() == 0.0)
        }) {
            return Err("a step's version is not a version".into());
        }
        if !config.is_object() {
            return Err("agents.config is not an object".into());
        }
        let mut pipelines: Vec<&Value> = Vec::new();
        for step in &steps {
            if !pipelines.contains(&&step["pipelineId"]) {
                pipelines.push(&step["pipelineId"]);
            }
        }
        Ok(json!({
            "pipelineCount": pipelines.len(),
            "steps": steps,
            "id": text(&row[0], "agents.id")?,
            "name": text(&row[1], "agents.name")?,
            "role": text(&row[2], "agents.role")?,
            "provider": text(&row[3], "agents.provider")?,
            "model": match &row[4] { Sql::Null => Value::Null, other => Value::String(text(other, "agents.model")?) },
            "enabled": js::drizzle_bool(rusqlite::types::ValueRef::from(&row[5])),
            "archivedAt": match &row[6] { Sql::Null => Value::Null, other => number(other, "agents.archived_at")? },
            "instructions": text(&row[7], "agents.instructions")?,
            "defaultInstructions": default_instructions,
            "builtin": matches!(&row[2], Sql::Text(role) if registry::is_builtin_role(role)),
            "config": config,
            "projectId": match &row[9] { Sql::Null => Value::Null, other => Value::String(text(other, "agents.project_id")?) },
        }))
    };
    Ok(view().ok())
}

/// `{ saved: false, agent: null, problem, changedSteps: [], locked }`.
fn not_copied(problem: &str, locked: Value) -> Value {
    json!({ "saved": false, "agent": null, "problem": problem, "changedSteps": [], "locked": locked })
}

/// The `agents:customise` handler, after the router's door and its lock: `customiseAgent`'s checks, the lock a
/// rewrite of each of the project's pipelines would meet (`sectionLockFor(db, "pipeline:save",
/// { pipelineId })`, asked of the backend), then the copy in one transaction. Announced only when
/// a copy was made.
fn customise(writer: Arc<Writer>, prompts: Arc<PathBuf>, request: Request) -> Answer {
    Box::pin(async move {
        let payload = as_the_person(request.payload.as_ref());
        let channel = request.channel.clone();
        let internal = json!({ "ok": false, "error": { "message": "Internal error" } });
        let failed = |error: String| {
            eprintln!("[eo-shell] {channel} could not be written: {error}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        };
        let (agent_id, project_id) = match customise_payload(payload.as_ref()) {
            Ok(payload) => payload,
            Err(issues) => return super::refused(&channel, issues),
        };
        let plan =
            match writer.write(|transaction| plan_customise(transaction, &agent_id, &project_id)) {
                Ok(plan) => plan,
                Err(error) => return failed(error),
            };
        let (source, project_id, project_name, repoint) = match plan {
            Plan::Refused(problem) => return super::ok(not_copied(&problem, Value::Null)),
            Plan::Copy {
                source,
                project_id,
                project_name,
                repoint,
            } => (source, project_id, project_name, repoint),
        };
        let mut pipelines: Vec<String> = Vec::new();
        for step in &repoint {
            let pipeline = js_text(&step["pipelineId"]);
            if !pipelines.contains(&pipeline) {
                pipelines.push(pipeline);
            }
        }
        for pipeline in &pipelines {
            let refusal = match writer
                .section_lock("pipeline:save", Some(&json!({ "pipelineId": pipeline })))
                .await
            {
                Ok(None) => continue,
                Ok(Some(refusal)) => refusal,
                Err(error) => {
                    eprintln!("[eo-shell] {channel} could not ask the section lock: {error}");
                    return internal;
                }
            };
            let lock = refusal["error"]["lock"].clone();
            let held: Vec<Value> = repoint
                .iter()
                .filter(|step| js_text(&step["pipelineId"]) == *pipeline)
                .cloned()
                .collect();
            let by = match &lock["publishedBy"] {
                Value::Null => String::new(),
                by => format!(" {} published it.", js_text(by)),
            };
            let problem = format!(
                "The {} section is managed by your organisation.{by} A copy of {} for {} would change {} to name the copy, and {} pipeline is your administrator's to change, so nothing was copied.",
                js_text(&lock["section"]),
                interpolated(&source.name),
                interpolated(&project_name),
                steps_in_words(&held),
                if held.len() == 1 {
                    "that step's"
                } else {
                    "those steps'"
                },
            );
            return super::ok(not_copied(&problem, lock));
        }
        let now = writer.now();
        let copied = writer.write(|transaction| -> rusqlite::Result<(Copied, Option<Value>)> {
            transaction.execute_batch("SAVEPOINT customise")?;
            let copied = copy_agent(
                transaction,
                &source,
                &project_id,
                &project_name,
                &repoint,
                &prompts,
                now,
                &|| writer.new_id(),
            )?;
            let view = match &copied {
                Copied::Done { id, .. } => copy_view(transaction, id, &prompts)?,
                Copied::Back | Copied::Refused(_) => {
                    transaction.execute_batch("ROLLBACK TO customise")?;
                    None
                }
            };
            transaction.execute_batch("RELEASE customise")?;
            Ok((copied, view))
        });
        match copied {
            Err(error) => failed(error),
            Ok((Copied::Back, _)) => writer.forward(request).await,
            Ok((Copied::Refused(problem), _)) => super::ok(not_copied(&problem, Value::Null)),
            Ok((Copied::Done { changed, .. }, view)) => {
                writer.push("config:changed", json!({}));
                match view {
                    Some(agent) => super::ok(json!({
                        "saved": true,
                        "agent": agent,
                        "problem": null,
                        "changedSteps": changed,
                        "locked": null,
                    })),
                    None => json!({
                        "ok": false,
                        "error": {
                            "message": format!(
                                "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                            ),
                        },
                    }),
                }
            }
        }
    })
}

// ── withProposedActions (registry.ts) ───────────────────────────────

/// `z.string().default("")` of one key, `None` where zod would refuse it.
fn draft_string(object: &Map<String, Value>, key: &str) -> Option<String> {
    match object.get(key) {
        None => Some(String::new()),
        Some(value) => value.as_str().map(str::to_owned),
    }
}

/// A draft's result: `(key, label, meaning)`.
type DraftResult = (String, String, String);

/// One draft as `ActionDefinitionDraftSchema` takes it, where it takes it without a word to say;
/// `None` where zod would refuse it, which the backend says in zod's words.
fn proposed_draft(draft: &Value) -> Option<(RoleActionSave, Vec<DraftResult>)> {
    let draft = draft.as_object()?;
    let role = draft.get("role")?.as_str()?.to_owned();
    let action = draft.get("action")?.as_str()?.to_owned();
    let description = draft_string(draft, "description")?;
    let mut results = Vec::new();
    for result in draft.get("results")?.as_array()? {
        let result = result.as_object()?;
        results.push((
            result.get("key")?.as_str()?.to_owned(),
            draft_string(result, "label")?,
            draft_string(result, "meaning")?,
        ));
    }
    let fields = match draft.get("fields") {
        None => Map::new(),
        Some(Value::Object(fields)) => fields.clone(),
        Some(_) => return None,
    };
    let learning_review = match draft.get("learningReview") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return None,
    };
    Some((
        RoleActionSave {
            role,
            action,
            description,
            results: Some(results.clone()),
            fields,
            learning_review,
        },
        results,
    ))
}

/// A role's actions by name, in the order a `Map` keeps them.
type ByRole = Vec<(String, Vec<(String, Value)>)>;

/// `withProposedActions(registryForProject(db, null), proposed)` as `roles/architect.ts` reads it
/// (`testing/proposedActionsRecorder.ts`' `registryAnswer`): `ok`, the `problems` or the
/// `definitions`, and the `roleActions` `validatePipeline` holds an agent step's routes to — the
/// proposals laid over the installation's where every one may be written, the installation's
/// alone where not. `None` where the answer turns on what ajv would compile and this cannot vouch
/// for it (an installation's definition or a proposal outside the grammar
/// [`answer_compiles_surely`] holds to), or on a draft zod would refuse: the backend answers those.
pub(crate) fn with_proposed_actions(
    connection: &rusqlite::Connection,
    proposed: &[Value],
) -> Result<Option<Value>, String> {
    let Some(installed) = super::knowledge::defined_actions(connection)? else {
        return Ok(None);
    };
    // `roleActionFactsOf`: a definition's facts are its view short of the action's name.
    let facts = |mut view: Value| {
        let name = view["action"].as_str().unwrap_or_default().to_owned();
        if let Value::Object(fields) = &mut view {
            fields.shift_remove("action");
        }
        (name, view)
    };
    let mut by_role: ByRole = installed
        .into_iter()
        .map(|(role, actions)| (role, actions.into_iter().map(facts).collect()))
        .collect();
    let base = by_role.clone();
    let mut problems: Vec<String> = Vec::new();
    let mut definitions: Vec<Value> = Vec::new();
    for draft in proposed {
        let Some((save, results)) = proposed_draft(draft) else {
            return Ok(None);
        };
        let read = match read_definition_draft(&save, &results) {
            Ok(read) => read,
            Err(refused) => {
                problems.extend(
                    refused
                        .into_iter()
                        .map(|problem| format!("{}'s \"{}\": {problem}", save.role, save.action)),
                );
                continue;
            }
        };
        if !answer_compiles_surely(&read.results, &read.fields) {
            return Ok(None);
        }
        let view = json!({
            "description": read.description,
            "results": read.results,
            "packShipped": false,
            "fields": read.fields,
        });
        match by_role.iter_mut().find(|(held, _)| *held == read.role) {
            Some((_, actions)) => match actions.iter_mut().find(|(name, _)| *name == read.action) {
                Some(held) => held.1 = view,
                None => actions.push((read.action.clone(), view)),
            },
            None => by_role.push((read.role.clone(), vec![(read.action.clone(), view)])),
        }
        definitions.push(json!({
            "role": read.role,
            "action": read.action,
            "description": read.description,
            "results": read.results,
            "fields": read.fields,
        }));
    }
    let as_map = |by_role: ByRole| {
        let roles: Vec<Value> = by_role
            .into_iter()
            .map(|(role, actions)| {
                let actions: Vec<Value> = actions
                    .into_iter()
                    .map(|(action, facts)| json!([action, facts]))
                    .collect();
                json!([role, { "$map": actions }])
            })
            .collect();
        json!({ "$map": roles })
    };
    Ok(Some(if problems.is_empty() {
        json!({ "ok": true, "definitions": definitions, "roleActions": as_map(by_role) })
    } else {
        json!({ "ok": false, "problems": problems, "roleActions": as_map(base) })
    }))
}
