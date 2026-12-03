//! The assistant's cards for command-line tools (`roles/cliToolCards.ts`, EO-822, EO-859,
//! EO-860): adding one to the catalogue, and giving one to an agent or taking it away.
//!
//! Which programs agents are told to reach for is a person's decision, so nothing here writes the
//! catalogue or an agent's ticks: these say whether a card can be offered (invariant 8: a card
//! that cannot is a sentence the next turn can act on), what it says, what it shows, and what
//! pressing it would send — each read from the database now rather than taken from the agent's
//! word (invariant 5). Every function here only reads.

use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bound, first, js, text as sql_text};
use crate::core::store::{Outcome, Store};
use crate::ported::js_trim;

use super::{field, text};

type Read<T> = rusqlite::Result<T>;

/// A catalogued CLI (`CliTool`), as far as the cards read one.
#[derive(Clone)]
struct Tool {
    id: String,
    name: String,
    command: String,
    archived: bool,
}

/// An agent (`Agent`), as far as the cards read one.
#[derive(Clone)]
struct Agent {
    id: String,
    name: String,
}

fn tool_of(row: &[Sql]) -> Tool {
    Tool {
        id: sql_text(&row[0]).unwrap_or_default(),
        name: sql_text(&row[1]).unwrap_or_default(),
        command: sql_text(&row[2]).unwrap_or_default(),
        archived: row[3] != Sql::Null,
    }
}

/// `getCliTool(db, id)`.
fn get_cli_tool(connection: &Connection, id: &str) -> Read<Option<Tool>> {
    Ok(first(
        connection,
        "SELECT id, name, command, archived_at FROM cli_tools WHERE cli_tools.id = ?1",
        &[bound(id)],
    )?
    .map(|row| tool_of(&row)))
}

/// `getCliToolByCommand(db, command)`.
fn get_cli_tool_by_command(connection: &Connection, command: &str) -> Read<Option<Tool>> {
    Ok(first(
        connection,
        "SELECT id, name, command, archived_at FROM cli_tools WHERE cli_tools.command = ?1",
        &[bound(command)],
    )?
    .map(|row| tool_of(&row)))
}

/// `getAgent(db, id)`, and whether it has been deleted.
fn get_agent(connection: &Connection, id: &str) -> Read<Option<(Agent, bool)>> {
    Ok(first(
        connection,
        "SELECT id, name, deleted_at FROM agents WHERE agents.id = ?1",
        &[bound(id)],
    )?
    .map(|row| {
        (
            Agent {
                id: sql_text(&row[0]).unwrap_or_default(),
                name: crate::core::roles::template(Some(&js(&row[1]))),
            },
            row[2] != Sql::Null,
        )
    }))
}

/// `liveAgent(db, agentId)`: an agent that has not been deleted.
fn live_agent(connection: &Connection, agent_id: &str) -> Read<Option<Agent>> {
    Ok(get_agent(connection, agent_id)?.and_then(|(agent, deleted)| (!deleted).then_some(agent)))
}

/// `getAgentCliTools(db, agentId).cliToolIds`: the CLIs attached to it, in the catalogue's order.
fn attached_ids(connection: &Connection, agent_id: &str) -> Read<Vec<String>> {
    Ok(all(
        connection,
        "SELECT cli_tools.id FROM cli_tools WHERE cli_tools.id IN \
         (SELECT cli_tool_id FROM agent_cli_tools WHERE agent_cli_tools.agent_id = ?1) \
         ORDER BY cli_tools.name ASC, cli_tools.command ASC",
        &[bound(agent_id)],
    )?
    .into_iter()
    .filter_map(|row| sql_text(&row[0]))
    .collect())
}

/// `field.trim()`.
fn trimmed<'a>(value: &'a Value, key: &str) -> &'a str {
    js_trim(text(value, key).unwrap_or_default())
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    field(value, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `readCliToolDraft(card)`, the gated port's answer.
fn read_draft(card: &Value) -> Outcome<Value> {
    core_schemas_clitools_rs::port::read_cli_tool_draft(json!({
        "name": field(card, "name").cloned().unwrap_or(Value::Null),
        "command": field(card, "command").cloned().unwrap_or(Value::Null),
        "description": field(card, "description").cloned().unwrap_or(Value::Null),
    }))
    .map_err(super::thrown)
}

/// `isCliToolCard(card)`.
pub fn is_cli_tool_card(card: &Value) -> bool {
    matches!(
        text(card, "kind"),
        Some("cliToolAdd" | "cliToolAttach" | "cliToolsAssign")
    )
}

/// `cliToolAddProblem(db, card)`: the draft's own problems, then a command another row runs.
fn add_problem(connection: &Connection, card: &Value) -> Read<Result<Option<String>, String>> {
    let read = match read_draft(card) {
        Ok(read) => read,
        Err(thrown) => return Ok(Err(thrown.0)),
    };
    if read["ok"] != Value::Bool(true) {
        let problems: Vec<&str> = read["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        return Ok(Ok(Some(problems.join(" "))));
    }
    let command = read["command"].as_str().unwrap_or_default();
    Ok(Ok(get_cli_tool_by_command(connection, command)?.map(|taken| {
        if taken.archived {
            format!(
                "An archived command-line tool, \"{}\", already runs `{command}`. Restore it instead.",
                taken.name
            )
        } else {
            format!("\"{}\" already runs `{command}` (id: {}).", taken.name, taken.id)
        }
    })))
}

/// Runs a read that may throw what the TypeScript throws.
fn reading<T>(
    store: &Store,
    read: impl FnOnce(&Connection) -> Read<Result<T, String>>,
) -> Outcome<T> {
    store.read(read)?.map_err(super::thrown)
}

/// `cliToolAddProblem(db, card)`.
pub fn cli_tool_add_problem(store: &Store, card: &Value) -> Outcome<Option<String>> {
    reading(store, |connection| add_problem(connection, card))
}

/// `cliToolCardRefusal(db, card)`: why the card cannot be offered at all, or `None`.
pub fn cli_tool_card_refusal(store: &Store, card: &Value) -> Outcome<Option<String>> {
    reading(store, |connection| refusal(connection, card))
}

fn refusal(connection: &Connection, card: &Value) -> Read<Result<Option<String>, String>> {
    match text(card, "kind") {
        Some("cliToolsAssign") => return assign_refusal(connection, card),
        Some("cliToolAdd") => {
            if let Some(taken) = get_cli_tool_by_command(connection, trimmed(card, "command"))?
                && !taken.archived
            {
                return Ok(Ok(Some(format!(
                    "No card was offered: \"{}\" already runs `{}`, with the id {}. \
                     To give it to an agent, offer a `cliToolsAssign` card naming that id in `give`.",
                    taken.name, taken.command, taken.id
                ))));
            }
            return Ok(add_problem(connection, card)?
                .map(|problem| problem.map(|problem| format!("No card was offered: {problem}"))));
        }
        _ => {}
    }
    let agent_id = text(card, "agentId").unwrap_or_default();
    let Some(agent) = live_agent(connection, agent_id)? else {
        return Ok(Ok(Some(format!(
            "No card was offered: there is no agent with the ID \"{agent_id}\". Read the agents with `agents_list` and name one by the ID it gives."
        ))));
    };
    let tool_id = text(card, "cliToolId").unwrap_or_default();
    let Some(tool) = get_cli_tool(connection, tool_id)? else {
        return Ok(Ok(Some(format!(
            "No card was offered: there is no command-line tool with the ID \"{tool_id}\". Read the catalogue with `cli_tools_list`, \
             or add the program in a `cliToolsAssign` card's `add` when it is not in it."
        ))));
    };
    let attached = field(card, "attached") == Some(&Value::Bool(true));
    if attached && tool.archived {
        return Ok(Ok(Some(format!(
            "No card was offered: \"{}\" is archived, so an agent given it would be told nothing. A person restores it on the Agent tools screen first.",
            tool.name
        ))));
    }
    if attached_ids(connection, &agent.id)?.contains(&tool.id) == attached {
        return Ok(Ok(Some(format!(
            "No card was offered: {} {} \"{}\", so there is nothing to change.",
            agent.name,
            if attached {
                "already has"
            } else {
                "does not have"
            },
            tool.name
        ))));
    }
    Ok(Ok(None))
}

/// `cliToolCardDetail(db, card, detection)`: `{ detail }` or `{ problem }`.
pub fn cli_tool_card_detail(store: &Store, card: &Value, detection: &Value) -> Outcome<Value> {
    reading(store, |connection| {
        if text(card, "kind") == Some("cliToolAdd") {
            let read = match read_draft(card) {
                Ok(read) => read,
                Err(thrown) => return Ok(Err(thrown.0)),
            };
            let ok = read["ok"] == Value::Bool(true);
            let pick = |key: &str| {
                if ok {
                    read[key].clone()
                } else {
                    Value::String(trimmed(card, key).to_owned())
                }
            };
            let problem = match add_problem(connection, card)? {
                Ok(problem) => problem,
                Err(thrown) => return Ok(Err(thrown)),
            };
            return Ok(Ok(json!({
                "detail": {
                    "kind": "cliToolAdd",
                    "name": pick("name"),
                    "command": pick("command"),
                    "description": pick("description"),
                    "detection": detection,
                    "problem": problem,
                }
            })));
        }
        let Some(agent) = live_agent(connection, text(card, "agentId").unwrap_or_default())? else {
            return Ok(Ok(
                json!({ "problem": "The agent this card was about no longer exists." }),
            ));
        };
        let Some(tool) = get_cli_tool(connection, text(card, "cliToolId").unwrap_or_default())?
        else {
            return Ok(Ok(
                json!({ "problem": "The command-line tool this card was about no longer exists." }),
            ));
        };
        let current = attached_ids(connection, &agent.id)?.contains(&tool.id);
        Ok(Ok(json!({
            "detail": {
                "kind": "cliToolAttach",
                "agentId": agent.id,
                "agentName": agent.name,
                "cliToolId": tool.id,
                "cliToolName": tool.name,
                "command": tool.command,
                "attached": field(card, "attached").cloned().unwrap_or(Value::Null),
                "current": current,
                "archived": tool.archived,
            }
        })))
    })
}

/// `cliToolCardBody(db, card)`: what the card says in prose, which a later turn reads back.
pub fn cli_tool_card_body(store: &Store, card: &Value) -> Outcome<String> {
    store.read(|connection| body(connection, card))
}

fn body(connection: &Connection, card: &Value) -> Read<String> {
    match text(card, "kind") {
        Some("cliToolsAssign") => return assign_body(connection, card),
        Some("cliToolAdd") => {
            let description = trimmed(card, "description");
            let description = if description.is_empty() {
                String::new()
            } else {
                format!(" — “{description}”")
            };
            return Ok(format!(
                "**Add** the command-line tool “{}” (`{}`) to the catalogue{description}. \
                 The card shows whether it is installed on this machine. Nothing is saved until Add is pressed, and no agent is told about it until one is given it.",
                trimmed(card, "name"),
                trimmed(card, "command")
            ));
        }
        _ => {}
    }
    let agent = get_agent(connection, text(card, "agentId").unwrap_or_default())?
        .map_or_else(|| "the agent".to_owned(), |(agent, _)| agent.name);
    let name = get_cli_tool(connection, text(card, "cliToolId").unwrap_or_default())?.map_or_else(
        || "the command-line tool".to_owned(),
        |tool| format!("the command-line tool “{}” (`{}`)", tool.name, tool.command),
    );
    Ok(if field(card, "attached") == Some(&Value::Bool(true)) {
        format!(
            "**Give** {agent} {name}. It is told about it from its next dispatch, when EO finds the program installed; nothing changes until the button on the card is pressed."
        )
    } else {
        format!(
            "**Take** {name} away from {agent}. Nothing changes until the button on the card is pressed."
        )
    })
}

// ── Several CLIs for several agents, in one press (EO-859) ──────────

/// One agent × CLI a `cliToolsAssign` card names, resolved against the database now.
struct AssignRow {
    agent_id: String,
    agent: Option<Agent>,
    cli: String,
    give: bool,
    tool: Option<Tool>,
    add: Option<Value>,
    current: bool,
}

/// `assignRows(db, card)`: per agent, its gives and then its takes.
fn assign_rows(connection: &Connection, card: &Value) -> Read<Vec<AssignRow>> {
    let adds = array(card, "add");
    let add_of = |cli: &str| {
        adds.iter()
            .find(|entry| trimmed(entry, "command") == js_trim(cli))
            .cloned()
    };
    let mut rows = Vec::new();
    for entry in array(card, "agents") {
        let agent_id = text(entry, "agentId").unwrap_or_default().to_owned();
        let agent = live_agent(connection, &agent_id)?;
        let attached = match &agent {
            None => Vec::new(),
            Some(agent) => attached_ids(connection, &agent.id)?,
        };
        for (key, give) in [("give", true), ("take", false)] {
            for cli in array(entry, key) {
                let cli = cli.as_str().unwrap_or_default().to_owned();
                let tool = get_cli_tool(connection, &cli)?;
                rows.push(AssignRow {
                    agent_id: agent_id.clone(),
                    agent: agent.clone(),
                    add: if tool.is_none() { add_of(&cli) } else { None },
                    current: tool
                        .as_ref()
                        .is_some_and(|tool| attached.contains(&tool.id)),
                    cli,
                    give,
                    tool,
                });
            }
        }
    }
    Ok(rows)
}

/// `inPlace(row)`: already as the card asks.
fn in_place(row: &AssignRow) -> bool {
    row.agent.is_some() && (row.tool.is_some() || row.add.is_some()) && row.current == row.give
}

/// `cliWords(row)`.
fn cli_words(row: &AssignRow) -> String {
    if let Some(tool) = &row.tool {
        return format!("“{}”", tool.name);
    }
    if let Some(add) = &row.add {
        return format!("“{}”", trimmed(add, "name"));
    }
    format!("“{}”", row.cli)
}

/// `agentWords(row)`.
fn agent_words(row: &AssignRow) -> String {
    row.agent.as_ref().map_or_else(
        || format!("the agent {}", row.agent_id),
        |agent| agent.name.clone(),
    )
}

/// `rowWords(row)`.
fn row_words(row: &AssignRow) -> String {
    if row.give {
        format!("giving {} {}", agent_words(row), cli_words(row))
    } else {
        format!("taking {} away from {}", cli_words(row), agent_words(row))
    }
}

/// `assignRowProblem(row)`.
fn assign_row_problem(row: &AssignRow) -> Option<String> {
    if row.agent.is_none() {
        return Some("That agent no longer exists.".into());
    }
    if row.tool.is_none() && row.add.is_none() {
        return Some("That command-line tool no longer exists.".into());
    }
    match &row.tool {
        Some(tool) if row.give && tool.archived => Some(format!(
            "“{}” is archived. Restore it on the Agent tools screen first.",
            tool.name
        )),
        _ => None,
    }
}

/// `LOOKS_LIKE_AN_ID`.
fn looks_like_an_id(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// `cliToolsAssignRefusal(db, card)`.
fn assign_refusal(connection: &Connection, card: &Value) -> Read<Result<Option<String>, String>> {
    for (index, entry) in array(card, "add").iter().enumerate() {
        let command = trimmed(entry, "command");
        if let Some(taken) = get_cli_tool_by_command(connection, command)? {
            return Ok(Ok(Some(if taken.archived {
                format!(
                    "No card was offered: an archived command-line tool, \"{}\", already runs `{}`, with the id {}. \
                     A person restores it on the Agent tools screen; then leave it out of `add` and name that id in `give`.",
                    taken.name, taken.command, taken.id
                )
            } else {
                format!(
                    "No card was offered: \"{}\" already runs `{}`, with the id {}. \
                     Leave it out of `add` and name that id in `give` instead.",
                    taken.name, taken.command, taken.id
                )
            })));
        }
        let problem = match add_problem(connection, entry)? {
            Ok(problem) => problem,
            Err(thrown) => return Ok(Err(thrown)),
        };
        if let Some(problem) = problem {
            let name = trimmed(entry, "name");
            let named: Vec<String> = [
                (!name.is_empty()).then(|| format!("“{name}”")),
                (!command.is_empty()).then(|| format!("`{command}`")),
            ]
            .into_iter()
            .flatten()
            .collect();
            let named = if named.is_empty() {
                String::new()
            } else {
                format!(" ({})", named.join(", "))
            };
            return Ok(Ok(Some(format!(
                "No card was offered: `add` entry {}{named} would be refused: {problem} Fix that entry or leave it out.",
                index + 1
            ))));
        }
    }
    for entry in array(card, "agents") {
        let agent_id = text(entry, "agentId").unwrap_or_default();
        if live_agent(connection, agent_id)?.is_none() {
            return Ok(Ok(Some(format!(
                "No card was offered: there is no agent with the ID \"{agent_id}\". Read the agents with `agents_list` and name one by the ID it gives."
            ))));
        }
    }
    let rows = assign_rows(connection, card)?;
    for row in &rows {
        if row.tool.is_none() && row.add.is_none() {
            if let Some(by_command) = get_cli_tool_by_command(connection, js_trim(&row.cli))? {
                return Ok(Ok(Some(format!(
                    "No card was offered: \"{}\" is a command, not an id. The catalogue has it as \"{}\", with the id {}: \
                     name that id instead. A command names only a CLI this card adds in `add`.",
                    row.cli, by_command.name, by_command.id
                ))));
            }
            if looks_like_an_id(&row.cli) {
                return Ok(Ok(Some(format!(
                    "No card was offered: there is no command-line tool with the ID \"{}\". Read the catalogue with `cli_tools_list` and name one by the ID it gives, \
                     or add the program in `add` and name it by its command.",
                    row.cli
                ))));
            }
            return Ok(Ok(Some(format!(
                "No card was offered: \"{}\" is neither the ID of a catalogued command-line tool nor the command of one of this card's `add` entries. \
                 Name a CLI by the ID `cli_tools_list` gives, or add it in `add` and name it by its command.",
                row.cli
            ))));
        }
        if let Some(tool) = &row.tool
            && row.give
            && tool.archived
        {
            return Ok(Ok(Some(format!(
                "No card was offered: \"{}\" is archived, so {} would be told nothing about it. A person restores it on the Agent tools screen first.",
                tool.name,
                agent_words(row)
            ))));
        }
    }
    if array(card, "add").is_empty() && rows.iter().all(in_place) {
        let already: Vec<String> = rows
            .iter()
            .map(|row| {
                format!(
                    "{} {} {}",
                    agent_words(row),
                    if row.current {
                        "already has"
                    } else {
                        "does not have"
                    },
                    cli_words(row)
                )
            })
            .collect();
        return Ok(Ok(Some(format!(
            "No card was offered: every row is already in place ({}), so there is nothing to change.",
            already.join("; ")
        ))));
    }
    Ok(Ok(None))
}

/// `cliToolsAssignDetail(db, card, detections)`.
pub fn cli_tools_assign_detail(
    store: &Store,
    card: &Value,
    detections: &[Value],
) -> Outcome<Value> {
    reading(store, |connection| {
        let mut adds = Vec::new();
        for (index, entry) in array(card, "add").iter().enumerate() {
            let read = match read_draft(entry) {
                Ok(read) => read,
                Err(thrown) => return Ok(Err(thrown.0)),
            };
            let ok = read["ok"] == Value::Bool(true);
            let problem = match add_problem(connection, entry)? {
                Ok(problem) => problem,
                Err(thrown) => return Ok(Err(thrown)),
            };
            adds.push(json!({
                "name": if ok { read["name"].clone() } else { Value::String(trimmed(entry, "name").to_owned()) },
                "command": trimmed(entry, "command"),
                "description": if ok { read["description"].clone() } else { Value::String(trimmed(entry, "description").to_owned()) },
                "detection": detections.get(index).cloned().unwrap_or(Value::Null),
                "problem": problem,
            }));
        }
        let rows: Vec<Value> = assign_rows(connection, card)?
            .iter()
            .map(|row| {
                let add_command = row
                    .add
                    .as_ref()
                    .map(|add| trimmed(add, "command").to_owned());
                json!({
                    "agentId": row.agent_id,
                    "agentName": agent_words(row),
                    "cli": row.cli,
                    "cliToolId": row.tool.as_ref().map(|tool| tool.id.clone()),
                    "add": add_command,
                    "cliToolName": row.tool.as_ref().map(|tool| tool.name.clone())
                        .or_else(|| row.add.as_ref().map(|add| trimmed(add, "name").to_owned()))
                        .unwrap_or_else(|| row.cli.clone()),
                    "command": row.tool.as_ref().map(|tool| tool.command.clone())
                        .or_else(|| add_command.clone())
                        .unwrap_or_else(|| row.cli.clone()),
                    "give": row.give,
                    "current": row.current,
                    "inPlace": in_place(row),
                    "problem": assign_row_problem(row),
                })
            })
            .collect();
        Ok(Ok(
            json!({ "kind": "cliToolsAssign", "adds": adds, "rows": rows }),
        ))
    })
}

/// `listed(words)`: "a", "a and b", "a, b and c".
fn listed(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `agentSentences(rows)`: one per agent, what it is given and what it loses.
fn agent_sentences(rows: &[AssignRow]) -> Vec<String> {
    let mut agents: Vec<&str> = Vec::new();
    for row in rows {
        if !agents.contains(&row.agent_id.as_str()) {
            agents.push(&row.agent_id);
        }
    }
    agents
        .into_iter()
        .map(|agent_id| {
            let own: Vec<&AssignRow> = rows.iter().filter(|row| row.agent_id == agent_id).collect();
            let name = agent_words(own[0]);
            let named = |row: &&AssignRow| {
                let note = if !in_place(row) {
                    ""
                } else if row.give {
                    " (it already has it)"
                } else {
                    " (it does not have it)"
                };
                format!("{}{note}", cli_words(row))
            };
            let gives: Vec<String> = own.iter().filter(|row| row.give).map(named).collect();
            let takes: Vec<String> = own.iter().filter(|row| !row.give).map(named).collect();
            let parts: Vec<String> = [
                (!gives.is_empty()).then(|| format!("is given {}", listed(&gives))),
                (!takes.is_empty()).then(|| format!("loses {}", listed(&takes))),
            ]
            .into_iter()
            .flatten()
            .collect();
            format!("**{name}** {}.", parts.join(", and "))
        })
        .collect()
}

/// `addWords(entry)`.
fn add_words(entry: &Value) -> String {
    let description = trimmed(entry, "description");
    let description = if description.is_empty() {
        String::new()
    } else {
        format!(" — “{description}”")
    };
    format!(
        "“{}” (`{}`){description}",
        trimmed(entry, "name"),
        trimmed(entry, "command")
    )
}

/// `cliToolsAssignBody(db, card)`.
fn assign_body(connection: &Connection, card: &Value) -> Read<String> {
    let adds = array(card, "add");
    if array(card, "agents").is_empty() {
        let count = adds.len();
        let lines: Vec<String> = adds
            .iter()
            .map(|entry| format!("- {}", add_words(entry)))
            .collect();
        return Ok([
            if count == 1 {
                "**Add** this command-line tool to the catalogue:".to_owned()
            } else {
                format!("**Add** these {count} command-line tools to the catalogue:")
            },
            lines.join("\n"),
            format!(
                "The card shows whether {} installed on this machine. Every row starts ticked and the person may untick any; \
                 nothing is saved until the button on the card is pressed, and no agent is told about a CLI added here until one is given it.",
                if count == 1 { "it is" } else { "each is" }
            ),
        ]
        .join("\n\n"));
    }
    let mut parts: Vec<String> = adds
        .iter()
        .map(|entry| {
            let description = trimmed(entry, "description");
            let description = if description.is_empty() {
                String::new()
            } else {
                format!(" — “{description}”")
            };
            format!(
                "**Add** the command-line tool “{}” (`{}`) to the catalogue{description}.",
                trimmed(entry, "name"),
                trimmed(entry, "command")
            )
        })
        .collect();
    parts.extend(agent_sentences(&assign_rows(connection, card)?));
    parts.push(
        "Each agent is told about a CLI it is given from its next dispatch, when EO finds the program installed. \
         Every row starts ticked and the person may untick any; nothing changes until the button on the card is pressed."
            .to_owned(),
    );
    Ok(parts.join("\n\n"))
}

/// `cliToolsAssignPress(db, card, unticked)`: the ticked adds and the ticked rows that change
/// something; an unticked add takes every give of its new CLI with it.
pub fn cli_tools_assign_press(
    store: &Store,
    card: &Value,
    unticked: Option<&Value>,
) -> Outcome<Value> {
    store.read(|connection| {
        let unticked = unticked.filter(|unticked| !unticked.is_null());
        let unticked_adds: HashSet<String> = unticked
            .map(|unticked| array(unticked, "adds"))
            .unwrap_or_default()
            .iter()
            .map(|command| js_trim(command.as_str().unwrap_or_default()).to_owned())
            .collect();
        let unticked_rows = unticked.map(|unticked| array(unticked, "rows")).unwrap_or_default();
        let unticked_row = |row: &AssignRow| {
            row.add
                .as_ref()
                .is_some_and(|add| unticked_adds.contains(trimmed(add, "command")))
                || unticked_rows.iter().any(|left| {
                    text(left, "agentId") == Some(row.agent_id.as_str())
                        && text(left, "cli") == Some(row.cli.as_str())
                })
        };
        let all_adds = array(card, "add");
        let adds: Vec<&Value> = all_adds
            .iter()
            .filter(|entry| !unticked_adds.contains(trimmed(entry, "command")))
            .collect();
        let rows = assign_rows(connection, card)?;
        let ticked: Vec<&AssignRow> = rows.iter().filter(|row| !unticked_row(row) && !in_place(row)).collect();
        let agents: Vec<Value> = array(card, "agents")
            .iter()
            .map(|entry| {
                let agent_id = text(entry, "agentId").unwrap_or_default();
                let give: Vec<String> = ticked
                    .iter()
                    .filter(|row| row.agent_id == agent_id && row.give)
                    .map(|row| {
                        row.add
                            .as_ref()
                            .map_or_else(|| row.cli.clone(), |add| trimmed(add, "command").to_owned())
                    })
                    .collect();
                let take: Vec<String> = ticked
                    .iter()
                    .filter(|row| row.agent_id == agent_id && !row.give)
                    .map(|row| row.cli.clone())
                    .collect();
                json!({ "agentId": field(entry, "agentId").cloned().unwrap_or(Value::Null), "give": give, "take": take })
            })
            .filter(|entry| {
                entry["give"].as_array().is_some_and(|give| !give.is_empty())
                    || entry["take"].as_array().is_some_and(|take| !take.is_empty())
            })
            .collect();
        let mut left_out: Vec<String> = all_adds
            .iter()
            .filter(|entry| unticked_adds.contains(trimmed(entry, "command")))
            .map(|entry| {
                format!(
                    "adding “{}” (`{}`)",
                    trimmed(entry, "name"),
                    trimmed(entry, "command")
                )
            })
            .collect();
        left_out.extend(rows.iter().filter(|row| unticked_row(row) && !in_place(row)).map(row_words));
        let already: Vec<String> = rows
            .iter()
            .filter(|row| in_place(row))
            .map(|row| {
                format!(
                    "{} {} {}",
                    agent_words(row),
                    if row.current { "already had" } else { "did not have" },
                    cli_words(row)
                )
            })
            .collect();
        let request_adds: Vec<Value> = adds
            .iter()
            .map(|entry| {
                let mut add = Map::new();
                for key in ["name", "command", "description"] {
                    add.insert(key.into(), field(entry, key).cloned().unwrap_or(Value::Null));
                }
                Value::Object(add)
            })
            .collect();
        Ok(json!({
            "request": { "add": request_adds, "agents": agents.clone() },
            "unticked": left_out,
            "already": already,
            "empty": adds.is_empty() && agents.is_empty(),
        }))
    })
}

/// `cliToolsAssignedSaid(db, press, applied)`: what changed, and what was left out.
pub fn cli_tools_assigned_said(store: &Store, press: &Value, applied: &Value) -> Outcome<String> {
    store.read(|connection| {
        let mut sentences: Vec<String> = array(applied, "added")
            .iter()
            .map(|tool| {
                format!(
                    "Added the command-line tool “{}” (`{}`, id: {}) to the catalogue.",
                    super::template(field(tool, "name")),
                    super::template(field(tool, "command")),
                    super::template(field(tool, "id"))
                )
            })
            .collect();
        let ticks = array(applied, "ticks");
        let mut agents: Vec<String> = Vec::new();
        for tick in ticks {
            let agent_id = super::template(field(tick, "agentId"));
            if !agents.contains(&agent_id) {
                agents.push(agent_id);
            }
        }
        for agent_id in agents {
            let name = get_agent(connection, &agent_id)?
                .map_or_else(|| "The agent".to_owned(), |(agent, _)| agent.name);
            let named = |attached: bool| -> Read<Vec<String>> {
                let mut words = Vec::new();
                for tick in ticks {
                    if super::template(field(tick, "agentId")) != agent_id
                        || field(tick, "attached") != Some(&Value::Bool(attached))
                    {
                        continue;
                    }
                    let tool_id = super::template(field(tick, "cliToolId"));
                    let tool = get_cli_tool(connection, &tool_id)?;
                    words.push(format!("“{}”", tool.map_or(tool_id, |tool| tool.name)));
                }
                Ok(words)
            };
            let given = named(true)?;
            let taken = named(false)?;
            if !given.is_empty() {
                sentences.push(format!("Gave {name} {}.", listed(&given)));
            }
            if !taken.is_empty() {
                sentences.push(format!("Took {} away from {name}.", listed(&taken)));
            }
        }
        let words = |key: &str| -> Vec<String> {
            array(press, key)
                .iter()
                .map(|word| super::template(Some(word)))
                .collect()
        };
        let left_out = words("unticked");
        if !left_out.is_empty() {
            sentences.push(format!("Unticked, so not done: {}.", left_out.join("; ")));
        }
        let already = words("already");
        if !already.is_empty() {
            sentences.push(format!("Already in place: {}.", already.join("; ")));
        }
        if ticks.iter().any(|tick| field(tick, "attached") == Some(&Value::Bool(true))) {
            sentences.push(
                "An agent is told about a CLI it was given from its next dispatch, when EO finds the program installed on the machine it runs on."
                    .into(),
            );
        } else if !array(applied, "added").is_empty() && ticks.is_empty() {
            sentences.push("No agent is told about what was added until one is given it.".into());
        }
        Ok(sentences.join(" "))
    })
}
