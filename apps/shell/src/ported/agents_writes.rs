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
//! Left with the backend, because each needs what only the backend holds:
//!
//! - The section-locked writes: `agents:save`, `agents:customise`, `agents:archive`,
//!   `agents:delete`, `agentAttachments:set`, `roleActions:save`, `roleActions:delete`,
//!   `skills:save`, `skills:setEnabled`, `skills:archive`, `skills:setLocked` and
//!   `skills:restoreVersion`. `handleIpcRequest` asks `sectionLockFor` before it reads the
//!   payload, and the lock binds only where `isReplica(db)` is true — a predicate the device record
//!   registers in the backend's memory (`markReplica`) from whether this machine is signed in to
//!   an organisation. A published section's row is the same on a signed-out desktop, so the
//!   database alone cannot say whether the write is refused.
//! - Beyond the lock: `agents:save` and `agents:setBinding` ask the runtimes whether this
//!   machine's sandbox can start (`saveAgentChecked`, `setAgentBindingChecked`: they spawn the
//!   backend's binary), and `agents:save` reads the role registry built at start;
//!   `agents:archive` and `agents:delete` cancel the agent's runs through the engine;
//!   `skills:save` and `skills:setLocked` (unlocking) release held copies from the organisation's
//!   record (`releaseHeldSkillCopies` → `upsertReplicaSkill`); `skills:restoreVersion` goes
//!   through the record (`recordFor(db).restoreSkillVersion`), which for a moved project is the
//!   organisation's server.
//! - `mcpServers:save`, `mcpServers:setEnabled`, `mcpServers:setSecret`,
//!   `mcpServers:clearSecret`, `mcpServers:revealSecret`, `connectors:connectToken`,
//!   `connectors:connectOAuth` and `connectors:disconnect`: the secrets store and the keychain
//!   (`mcpServerSecrets`: each answer's server view lists the stored secret names, and a connect
//!   or disconnect writes or clears values there); `connectors:connectOAuth` also opens a browser
//!   and waits on the network.
//! - `mcpServers:archive` (and `mcpServers:save`): whether a published server may be archived
//!   is `policyProtectingCopies(db, isTheRecord())`, and `isTheRecord` asks the backend's memory
//!   whether a managed client is signed in.
//! - `mcp:setConfig`, `mcp:regenerateToken` and `mcp:registerWith`: EO's own MCP server, held in
//!   the backend's memory (`resources.mcp`), its token, and other programs' configuration files
//!   on disk.
//! - Not writes, and none of them the database's alone: `providers:capabilities` (asks the
//!   backend's CLI for live models), `providers:sandbox` (starts the sandbox once),
//!   `cliTools:detect` and `cliTools:draft` (look at this machine's PATH and run `--help`),
//!   `mcp:getStatus` and `mcp:detectClients`.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::{Map, Value, json};

use super::store::Store;
use super::write::{Writer, new_id};
use super::{expected, js, js_trim, object};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 5] = [
    "cliTools:save",
    "cliTools:archive",
    "cliTools:restore",
    "agentCliTools:set",
    "agentCliTools:assign",
];

/// `CLI_TOOL_NAME_MAX` and `CLI_TOOL_DESCRIPTION_MAX` (`packages/core/src/schemas/cliTools.ts`).
const NAME_MAX: usize = 80;
const DESCRIPTION_MAX: usize = 500;
const NO_SUCH_TOOL: &str = "That command-line tool no longer exists.";
const NO_SUCH_AGENT: &str = "That agent no longer exists.";

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    // Every read is made inside the write's own transaction, as the TypeScript's are.
    let _ = store;
    let save = Arc::clone(&writer);
    let archive = Arc::clone(&writer);
    let restore = Arc::clone(&writer);
    let set = Arc::clone(&writer);
    let assign = writer;
    router
        // `saveCliToolCommand`: the problems joined a line each, or the row as it now stands.
        .with("cliTools:save", move |request: Request| -> Answer {
            super::answer(&request, save_payload, |draft| {
                let saved = save.write(|transaction| save_tool(transaction, &draft, save.now()))?;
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
                let assigned = assign
                    .write(|transaction| assign_tools(transaction, &assignment, assign.now()))?;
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
fn string(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.boolean()`.
fn boolean(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<bool> {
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

fn agent_by(transaction: &Transaction<'_>, id: &str) -> rusqlite::Result<Option<Agent>> {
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
fn failure(message: String) -> rusqlite::Error {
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
            let id = Sql::Text(new_id());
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
) -> rusqlite::Result<Result<Assigned, String>> {
    transaction.execute_batch("SAVEPOINT assign")?;
    let assigned = assign_in(transaction, assignment, now)?;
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
        match save_tool(transaction, &draft, now)? {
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
