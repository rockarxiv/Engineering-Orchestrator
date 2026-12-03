//! `db/repos/agentAttachmentsRepo.ts`'s resolver (EO-106, EO-470, EO-819), which S4 left for the
//! spine: what an agent is given — its MCP servers, its skills and its command-line tools — read
//! as the TypeScript's `toServer`, `toSkill` and `toCliTool` read the rows, in the catalogues'
//! order, and narrowed to one run's scope (`skillsForRun`).
//!
//! One departure, below a fingerprint's notice for any row EO itself wrote: a server's
//! `connector` is carried as stored where the TypeScript parses it with `ConnectorSetupSchema`
//! (a value that fails that parse is `null` there).

use rusqlite::Connection;
use rusqlite::types::ValueRef;
use serde_json::{Map, Value, json};

fn column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Value> {
    Ok(match row.get_ref(index)? {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(text) => Value::String(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    })
}

/// Every row of `sql`, as a map from column name to value.
fn rows(
    connection: &Connection,
    sql: &str,
    parameters: &[&dyn rusqlite::ToSql],
) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut statement = connection.prepare(sql)?;
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let mut found = statement.query(parameters)?;
    let mut all = Vec::new();
    while let Some(row) = found.next()? {
        let mut fields = Map::new();
        for (index, name) in names.iter().enumerate() {
            fields.insert(name.clone(), column(row, index)?);
        }
        all.push(fields);
    }
    Ok(all)
}

fn get(row: &Map<String, Value>, key: &str) -> Value {
    row.get(key).cloned().unwrap_or(Value::Null)
}

fn text(row: &Map<String, Value>, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A `{ mode: "json" }` column, parsed; `null` where it does not parse.
fn json_of(row: &Map<String, Value>, key: &str) -> Value {
    match row.get(key) {
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn flag(row: &Map<String, Value>, key: &str) -> bool {
    row.get(key)
        .and_then(Value::as_i64)
        .is_some_and(|number| number != 0)
}

/// `toServer(row)`.
fn to_server(row: &Map<String, Value>) -> Value {
    let transport = text(row, "transport");
    let config = if transport == "stdio" {
        let args = json_of(row, "args");
        json!({
            "transport": "stdio",
            "command": row.get("command").and_then(Value::as_str).unwrap_or_default(),
            "args": if args.is_null() { json!([]) } else { args },
        })
    } else {
        let headers = json_of(row, "headers");
        let auth = match text(row, "auth_kind").as_str() {
            "bearer" => {
                json!({ "kind": "bearer", "tokenEnvName": row.get("bearer_token_env_name").and_then(Value::as_str).unwrap_or_default() })
            }
            "none" => json!({ "kind": "none" }),
            _ => json!({ "kind": "header" }),
        };
        json!({
            "transport": if transport == "sse" { "sse" } else { "http" },
            "url": row.get("url").and_then(Value::as_str).unwrap_or_default(),
            "headers": if headers.is_null() { json!({}) } else { headers },
            "auth": auth,
        })
    };
    let env_names = json_of(row, "env_names");
    json!({
        "id": get(row, "id"),
        "name": get(row, "name"),
        "description": get(row, "description"),
        "config": config,
        "envNames": if env_names.is_null() { json!([]) } else { env_names },
        "enabled": flag(row, "enabled"),
        "createdAt": get(row, "created_at"),
        "updatedAt": get(row, "updated_at"),
        "archivedAt": get(row, "archived_at"),
        "connector": json_of(row, "connector"),
    })
}

/// `toFiles(value)`: the `{ path, content }` entries, anything else dropped.
fn to_files(value: &Value) -> Value {
    Value::Array(
        value
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let path = entry.get("path")?.as_str()?;
                        let content = entry.get("content")?.as_str()?;
                        Some(json!({ "path": path, "content": content }))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// `toScope(scope, scopeId)`.
fn to_scope(scope: &str, scope_id: Option<&str>) -> Value {
    match scope {
        "global" => json!({ "kind": "global" }),
        "workspace" => json!({ "kind": "workspace", "workspaceId": scope_id.unwrap_or_default() }),
        "project" => json!({ "kind": "project", "projectId": scope_id.unwrap_or_default() }),
        _ => json!({ "kind": "project", "projectId": "" }),
    }
}

/// `toSkill(row)`.
fn to_skill(row: &Map<String, Value>) -> Value {
    json!({
        "id": get(row, "id"),
        "slug": get(row, "slug"),
        "name": get(row, "name"),
        "description": get(row, "description"),
        "body": get(row, "body"),
        "files": to_files(&json_of(row, "files")),
        "disableModelInvocation": flag(row, "disable_model_invocation"),
        "enabled": flag(row, "enabled"),
        "scope": to_scope(&text(row, "scope"), row.get("scope_id").and_then(Value::as_str)),
        "createdAt": get(row, "created_at"),
        "updatedAt": get(row, "updated_at"),
        "archivedAt": get(row, "archived_at"),
        "createdBy": if text(row, "created_by") == "agent" { "agent" } else { "person" },
        "locked": flag(row, "locked"),
    })
}

/// `toCliTool(row)`.
fn to_cli_tool(row: &Map<String, Value>) -> Value {
    json!({
        "id": get(row, "id"),
        "name": get(row, "name"),
        "command": get(row, "command"),
        "description": get(row, "description"),
        "archivedAt": get(row, "archived_at"),
        "createdAt": get(row, "created_at"),
        "updatedAt": get(row, "updated_at"),
    })
}

fn attached(
    connection: &Connection,
    table: &str,
    column: &str,
    agent_id: &str,
) -> rusqlite::Result<Vec<String>> {
    Ok(rows(
        connection,
        &format!("SELECT {column} FROM {table} WHERE agent_id = ?1"),
        &[&agent_id],
    )?
    .iter()
    .map(|row| text(row, column))
    .collect())
}

/// `resolveAgentAttachments(db, agentId)`: the servers and skills in their catalogues' order
/// (archived ones included, as `getAgentAttachments` orders by `listMcpServers(db, true)`), and
/// the live command-line tools attached.
pub fn resolve_agent_attachments(
    connection: &Connection,
    agent_id: &str,
) -> rusqlite::Result<Value> {
    let servers_attached = attached(connection, "agent_mcp_servers", "server_id", agent_id)?;
    let skills_attached = attached(connection, "agent_skills", "skill_id", agent_id)?;
    let tools_attached = attached(connection, "agent_cli_tools", "cli_tool_id", agent_id)?;
    let servers: Vec<Value> = if servers_attached.is_empty() {
        Vec::new()
    } else {
        rows(
            connection,
            "SELECT * FROM mcp_servers ORDER BY name ASC",
            &[],
        )?
        .iter()
        .filter(|row| servers_attached.contains(&text(row, "id")))
        .map(to_server)
        .collect()
    };
    let skills: Vec<Value> = if skills_attached.is_empty() {
        Vec::new()
    } else {
        rows(connection, "SELECT * FROM skills ORDER BY slug ASC", &[])?
            .iter()
            .filter(|row| skills_attached.contains(&text(row, "id")))
            .map(to_skill)
            .collect()
    };
    let cli_tools: Vec<Value> = if tools_attached.is_empty() {
        Vec::new()
    } else {
        rows(
            connection,
            "SELECT * FROM cli_tools ORDER BY name ASC, command ASC",
            &[],
        )?
        .iter()
        .filter(|row| row.get("archived_at").is_none_or(Value::is_null))
        .filter(|row| tools_attached.contains(&text(row, "id")))
        .map(to_cli_tool)
        .collect()
    };
    Ok(json!({ "servers": servers, "skills": skills, "cliTools": cli_tools }))
}

/// `resolveAgentAttachmentsForRun(db, agentId, scope)`: the skills narrowed to the run's scope.
pub fn resolve_agent_attachments_for_run(
    connection: &Connection,
    agent_id: &str,
    scope: &Value,
) -> rusqlite::Result<Value> {
    let mut resolved = resolve_agent_attachments(connection, agent_id)?;
    let skills = resolved["skills"].clone();
    let run = if scope.is_null() {
        None
    } else {
        Some(scope.clone())
    };
    let narrowed = core_schemas_skills_rs::port::skills_for_run(skills, run)
        .map_err(|error| rusqlite::Error::UserFunctionError(error.into()))?;
    resolved["skills"] = Value::Array(narrowed);
    Ok(resolved)
}

/// `resolveAgentCliTools(db, agentId)`.
pub fn resolve_agent_cli_tools(connection: &Connection, agent_id: &str) -> rusqlite::Result<Value> {
    Ok(resolve_agent_attachments(connection, agent_id)?["cliTools"].clone())
}
