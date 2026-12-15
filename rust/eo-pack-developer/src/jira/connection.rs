//! A project's Jira binding plus its stored token, as a client (`packs/developer/jira/connection.ts`,
//! J-01), and the binding written (`saveJiraBinding`, `db/repos`' Jira half).

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use eo_core::ported::js;
use eo_core::ported::write::Writer;

use super::client::{Connection, Flavour};
use super::credentials::Credentials;

/// What `jiraFor` answers: a client's connection, the project and its parsed binding.
#[derive(Debug, Clone)]
pub struct Bound {
    pub connection: Connection,
    pub project_id: String,
    pub binding: Map<String, Value>,
}

/// `jiraFor(db, context, projectId)`: the connection, or the sentence that says why not.
pub fn jira_for(
    connection: &rusqlite::Connection,
    credentials: &Credentials,
    project_id: &str,
) -> Result<Result<Bound, String>, String> {
    let read = || -> rusqlite::Result<_> {
        let project: Option<String> = connection
            .query_row(
                "SELECT name FROM projects WHERE id = ?1",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        let binding: Option<Sql> = connection
            .query_row(
                "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok((project, binding))
    };
    let (project, binding) = read().map_err(|error| error.to_string())?;
    let Some(project_name) = project else {
        return Ok(Err("That project no longer exists.".into()));
    };
    let binding = match binding {
        None => None,
        Some(config) => Some(parse_binding(&config)?),
    };
    let connected = binding.as_ref().is_some_and(is_bound);
    let Some(binding) = binding.filter(|_| connected) else {
        return Ok(Err("This project is not connected to Jira.".into()));
    };
    let connection_id = binding
        .get("connectionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let site = connection
        .query_row(
            "SELECT id, name, base_url, flavour, email FROM jira_connections WHERE id = ?1",
            [&connection_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((site_id, site_name, base_url, flavour, email)) = site else {
        return Ok(Err(format!(
            "{project_name} points at a Jira connection that no longer exists — pick one in Settings."
        )));
    };
    let Some(token) = credentials.read(&site_id)? else {
        return Ok(Err(format!(
            "{site_name} has no stored token on this machine — reconnect it in Settings. Every project using it is affected."
        )));
    };
    Ok(Ok(Bound {
        connection: Connection {
            base_url,
            flavour: if flavour == "cloud" {
                Flavour::Cloud
            } else {
                Flavour::DataCenter
            },
            email,
            token,
        },
        project_id: project_id.to_owned(),
        binding,
    }))
}

/// `jiraForWorkspace`: the same, one hop from a workspace to its project.
pub fn jira_for_workspace(
    connection: &rusqlite::Connection,
    credentials: &Credentials,
    workspace_id: &str,
) -> Result<Result<Bound, String>, String> {
    let project: Option<String> = connection
        .query_row(
            "SELECT projects.id FROM workspaces INNER JOIN projects ON projects.id = workspaces.project_id WHERE workspaces.id = ?1",
            [workspace_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    match project {
        None => Ok(Err(
            "That repository is not on a project, so it mirrors nowhere.".into(),
        )),
        Some(project_id) => jira_for(connection, credentials, &project_id),
    }
}

/// `JiraBindingConfigSchema.parse` of the stored config: zod's error where it refuses it.
pub fn parse_binding(config: &Sql) -> Result<Map<String, Value>, String> {
    let raw = match config {
        Sql::Text(text) => {
            serde_json::from_str::<Value>(text).map_err(|error| error.to_string())?
        }
        _ => return Err("connector_bindings.config is not text".into()),
    };
    eo_core::ported::workspaces::parse_jira_binding(&raw).ok_or_else(|| {
        "ZodError: connector_bindings.config is refused by JiraBindingConfigSchema".into()
    })
}

/// `isJiraBound`: a site and a project on it.
pub fn is_bound(binding: &Map<String, Value>) -> bool {
    let set = |key: &str| binding.get(key).is_some_and(js::truthy);
    set("connectionId") && set("projectKey")
}

/// `saveJiraBinding(db, projectId, patch)`: the patch laid over what is stored now, parsed, and
/// written, or a binding made where the project has none.
pub fn save_binding(
    writer: &Writer,
    project_id: &str,
    patch: Map<String, Value>,
) -> Result<(), String> {
    let now = writer.now();
    let fresh = writer.new_id();
    writer.write(|transaction| {
        let current: Option<(String, Sql)> = transaction
            .query_row(
                "SELECT id, config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
                [project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let mut merged = match &current {
            Some((_, config)) => parse_binding(config).map_err(eo_core::core::jobs::rows::broken)?,
            None => Map::new(),
        };
        merged.extend(patch);
        let config = eo_core::ported::workspaces::parse_jira_binding(&Value::Object(merged))
            .ok_or_else(|| eo_core::core::jobs::rows::broken("ZodError: the binding is refused by JiraBindingConfigSchema"))?;
        let text = Value::Object(config).to_string();
        match current {
            Some((id, _)) => transaction.execute(
                "UPDATE connector_bindings SET config = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![text, now, id],
            )?,
            None => transaction.execute(
                "INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES (?1, ?2, 'jira', ?3, ?4, ?4)",
                rusqlite::params![fresh, project_id, text, now],
            )?,
        };
        Ok(())
    })
}

/// `JIRA_ALWAYS_SENT_FIELDS`: what EO sends on every create, so never a field to fill in.
pub const ALWAYS_SENT: [&str; 6] = [
    "project",
    "issuetype",
    "summary",
    "description",
    "parent",
    "reporter",
];

/// `checkConnection(client, projectKey, issueType)`: each step in the order tried, stopping at
/// the first that fails, as `{ ok, steps: [{ name, ok, detail }] }`. `project_key` none checks the
/// site and the credential alone.
pub async fn check_connection(
    http: &super::client::Http,
    connection: &Connection,
    project_key: Option<&str>,
    issue_type: Option<&str>,
) -> Value {
    fn step(steps: &mut Vec<Value>, name: &str, run: Result<String, String>) -> bool {
        let ok = run.is_ok();
        let detail = run.unwrap_or_else(|error| error);
        steps.push(serde_json::json!({ "name": name, "ok": ok, "detail": detail }));
        ok
    }
    let mut steps: Vec<Value> = Vec::new();
    let authed = step(
        &mut steps,
        "Credentials",
        super::client::myself(http, connection)
            .await
            .map(|me| format!("Signed in as {me}"))
            .map_err(|error| error.message),
    );
    if !authed {
        return serde_json::json!({ "ok": false, "steps": steps });
    }
    let Some(project_key) = project_key else {
        return serde_json::json!({ "ok": true, "steps": steps });
    };
    let found = step(
        &mut steps,
        "Repository",
        super::client::project(http, connection, project_key)
            .await
            .map_err(|error| error.message),
    );
    if !found {
        return serde_json::json!({ "ok": false, "steps": steps });
    }
    let named = issue_type.map_or_else(|| "null".to_owned(), str::to_owned);
    let fields = super::client::create_meta(
        http,
        connection,
        project_key,
        issue_type.unwrap_or_default(),
    )
    .await
    .map_err(|error| error.message)
    .map(|fields| {
        if fields.is_empty() {
            return format!(
                "Jira listed no fields for \"{named}\" — check the issue type exists here and that you can create issues in this repository."
            );
        }
        let must_fill: Vec<String> = fields
            .iter()
            .filter(|field| {
                field.get("required").is_some_and(js::truthy)
                    && !ALWAYS_SENT
                        .contains(&field.get("id").and_then(Value::as_str).unwrap_or_default())
            })
            .map(|field| match field.get("name") {
                None | Some(Value::Null) => "undefined".to_owned(),
                Some(name) => super::client::js_string(name),
            })
            .collect();
        if must_fill.is_empty() {
            format!("\"{named}\" needs nothing beyond what EO already sends")
        } else {
            format!(
                "{} field(s) to fill in for \"{named}\": {}",
                must_fill.len(),
                must_fill.join(", ")
            )
        }
    });
    step(&mut steps, "Fields", fields);
    let ok = steps.iter().all(|entry| entry["ok"] == true);
    serde_json::json!({ "ok": ok, "steps": steps })
}
