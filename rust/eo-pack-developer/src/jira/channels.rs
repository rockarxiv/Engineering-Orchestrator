//! The pack's Jira settings and picker channels (`ipc/jiraCommands.ts`, `ipc/jiraImportCommands.ts`,
//! J-01 to J-05, KAN-22, KAN-130), answered on the core's actor under `pack-developer`: the
//! contract's request schemas as zod parses them, the handlers, the pushes `handlers.ts` makes
//! after them, and the `IpcResult` envelope.
//!
//! `jira:import` (W8 LD-2) re-reads the issue, writes the items through `import.rs`'s
//! `importIssue`, brings each one's files in as the pull does, and nudges the supervisor.
//!
//! The token is written here and never read back out to a caller: `credentialsConfigured` says
//! whether one is stored, and nothing in an answer carries one.

use std::rc::Rc;

use eo_core::core::outbound::drain::Owed;
use eo_core::core::store::Store;
use eo_core::ported::write::Writer;
use eo_core::ported::{expected, js_trim, object, ok, refused};
use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::client::{self, Connection, Flavour, Http};
use super::connection::{self as bound, check_connection, jira_for_workspace, parse_binding};
use super::credentials::Credentials;
use super::import;

/// The channels.
pub const CHANNELS: [&str; 16] = [
    "jiraConnections:list",
    "jiraConnections:save",
    "jiraConnections:remove",
    "jira:connect",
    "jira:disconnect",
    "jira:test",
    "jira:fields",
    "jira:saveConfig",
    "jira:statuses",
    "jira:saveStatusMap",
    "jira:saveTransitionFields",
    "jira:outbox",
    "jira:search",
    "jira:preview",
    "jira:import",
    "jira:pull",
];

/// What a handler answers, or what it threw.
type Answer = Result<Value, String>;

/// Everything a handler reaches: the writer's connection, the stored tokens and the client.
struct Context<'a> {
    writer: &'a Writer,
    store: &'a Store,
    credentials: Credentials,
    http: Rc<Http>,
}

thread_local! {
    /// One client for every channel on this thread, made when first asked for.
    static HTTP: std::cell::RefCell<Option<Rc<Http>>> = const { std::cell::RefCell::new(None) };
}

fn http() -> Result<Rc<Http>, String> {
    HTTP.with(|held| {
        if let Some(http) = held.borrow().as_ref() {
            return Ok(Rc::clone(http));
        }
        let http = Rc::new(Http::new()?);
        *held.borrow_mut() = Some(Rc::clone(&http));
        Ok(http)
    })
}

/// The tokens where this installation keeps them (the supervisor's [`eo_core::pack::home`]).
pub fn credentials() -> Result<Credentials, String> {
    let home =
        eo_core::pack::home().ok_or("the developer pack's Jira has no user data directory here")?;
    Ok(Credentials::at(&home.user_data, &home.keychain))
}

fn sql(error: rusqlite::Error) -> String {
    error.to_string()
}

/// A Jira site (`JiraConnectionRecord`).
struct Site {
    id: String,
    name: String,
    base_url: String,
    flavour: String,
    email: Option<String>,
}

impl Site {
    fn client(&self, token: String) -> Connection {
        Connection {
            base_url: self.base_url.clone(),
            flavour: flavour_of(&self.flavour),
            email: self.email.clone(),
            token,
        }
    }
}

fn flavour_of(flavour: &str) -> Flavour {
    if flavour == "cloud" {
        Flavour::Cloud
    } else {
        Flavour::DataCenter
    }
}

const SITE_COLUMNS: &str = "SELECT id, name, base_url, flavour, email FROM jira_connections";

fn site_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Site> {
    Ok(Site {
        id: row.get(0)?,
        name: row.get(1)?,
        base_url: row.get(2)?,
        flavour: row.get(3)?,
        email: row.get(4)?,
    })
}

/// `getJiraConnection(db, id)`.
fn site(writer: &Writer, id: &str) -> Result<Option<Site>, String> {
    writer.read(|connection| {
        connection
            .query_row(&format!("{SITE_COLUMNS} WHERE id = ?1"), [id], site_row)
            .optional()
    })
}

/// `listJiraConnections(db)`: oldest first.
fn sites(writer: &Writer) -> Result<Vec<Site>, String> {
    writer.read(|connection| {
        let mut statement =
            connection.prepare(&format!("{SITE_COLUMNS} ORDER BY created_at ASC"))?;
        let rows = statement.query_map([], site_row)?;
        rows.collect()
    })
}

/// A Jira binding: its row's id, its project and its parsed config.
type Binding = (String, String, Map<String, Value>);

/// `listJiraBindings(db)`: each binding's project and parsed config, oldest first.
fn bindings(connection: &rusqlite::Connection) -> Result<Vec<Binding>, String> {
    let rows: Vec<(String, String, Sql)> = {
        let mut statement = connection
            .prepare(
                "SELECT id, project_id, config FROM connector_bindings WHERE connector = 'jira' ORDER BY created_at ASC",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)?
    };
    rows.into_iter()
        .map(|(id, project, config)| Ok((id, project, parse_binding(&config)?)))
        .collect()
}

/// `projectsUsingConnection(db, id)`: the projects whose binding names this site, by id and name.
fn projects_using(writer: &Writer, id: &str) -> Result<Vec<(String, String)>, String> {
    writer
        .read(|connection| Ok(bindings(connection)))?
        .and_then(|bindings| {
            let mut users = Vec::new();
            for (_, project, config) in bindings {
                if config.get("connectionId").and_then(Value::as_str) != Some(id) {
                    continue;
                }
                let name: Option<String> = writer.read(|connection| {
                    connection
                        .query_row(
                            "SELECT name FROM projects WHERE id = ?1",
                            [&project],
                            |row| row.get(0),
                        )
                        .optional()
                })?;
                if let Some(name) = name {
                    users.push((project, name));
                }
            }
            Ok(users)
        })
}

/// `projectForWorkspace(db, id)`: the project a repository is on, or `projectFor`'s refusal.
fn project_for(writer: &Writer, workspace_id: &str) -> Result<Result<String, String>, String> {
    let project: Option<String> = writer.read(|connection| {
        connection
            .query_row(
                "SELECT projects.id FROM workspaces INNER JOIN projects ON projects.id = workspaces.project_id WHERE workspaces.id = ?1",
                [workspace_id],
                |row| row.get(0),
            )
            .optional()
    })?;
    Ok(project.ok_or_else(|| {
        "That repository is not on a project, so there is nothing to connect.".to_owned()
    }))
}

/// `getJiraBinding(db, projectId)`'s config.
fn binding(writer: &Writer, project_id: &str) -> Result<Option<Map<String, Value>>, String> {
    let config: Option<Sql> = writer.read(|connection| {
        connection
            .query_row(
                "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
                [project_id],
                |row| row.get(0),
            )
            .optional()
    })?;
    config.map(|config| parse_binding(&config)).transpose()
}

/// `connection.reason` or the client a repository's project is bound through.
fn bound_for(
    context: &Context<'_>,
    workspace_id: &str,
) -> Result<Result<bound::Bound, String>, String> {
    context.writer.read(|connection| {
        Ok(jira_for_workspace(
            connection,
            &context.credentials,
            workspace_id,
        ))
    })?
}

fn project_key(bound: &bound::Bound) -> String {
    super::text_of(bound.binding.get("projectKey"))
}

/// `${failed.name}: ${failed.detail}`, or that Jira could not be reached.
fn failed_step(check: &Value) -> Option<String> {
    if check["ok"] == true {
        return None;
    }
    Some(
        check["steps"]
            .as_array()
            .and_then(|steps| steps.iter().find(|step| step["ok"] != true))
            .map_or_else(
                || "Jira could not be reached.".to_owned(),
                |step| {
                    format!(
                        "{}: {}",
                        step["name"].as_str().unwrap_or_default(),
                        step["detail"].as_str().unwrap_or_default()
                    )
                },
            ),
    )
}

/// The connection as the list shows it (`JiraConnectionView`).
fn view(context: &Context<'_>, site: &Site) -> Answer {
    Ok(json!({
        "id": site.id,
        "name": site.name,
        "baseUrl": site.base_url,
        "flavour": site.flavour,
        "email": site.email,
        "credentialsConfigured": context.credentials.has(&site.id)?,
        "projectCount": projects_using(context.writer, &site.id)?.len(),
    }))
}

/// `jiraConnections:list`.
fn list(context: &Context<'_>) -> Answer {
    let connections = sites(context.writer)?
        .iter()
        .map(|site| view(context, site))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({ "connections": connections }))
}

/// `defaultConnectionName(baseUrl)`: the host, or the URL with its scheme and trailing slashes
/// gone.
fn default_connection_name(base_url: &str) -> String {
    if let Ok(url) = reqwest::Url::parse(base_url)
        && let Some(host) = url.host_str()
    {
        return match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
    }
    let lower = base_url.to_ascii_lowercase();
    let start = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        0
    };
    base_url[start..].trim_end_matches('/').to_owned()
}

/// `jiraConnections:save`'s request.
struct Save {
    id: Option<String>,
    name: String,
    base_url: String,
    flavour: String,
    email: Option<String>,
    token: Option<String>,
}

/// `saveJiraConnection`: the credential proved, then the site written and its token stored.
async fn save(context: &Context<'_>, input: Save) -> Answer {
    let existing = match &input.id {
        Some(id) => site(context.writer, id)?,
        None => None,
    };
    if input.id.is_some() && existing.is_none() {
        return Ok(json!({ "ok": false, "problem": "That Jira connection no longer exists." }));
    }
    let typed = input
        .token
        .as_deref()
        .map(js_trim)
        .filter(|token| !token.is_empty())
        .map(str::to_owned);
    let token = match (&typed, &existing) {
        (Some(token), _) => Some(token.clone()),
        (None, Some(site)) => context.credentials.read(&site.id)?,
        (None, None) => None,
    };
    let Some(token) = token else {
        return Ok(json!({ "ok": false, "problem": "A token is needed to reach Jira." }));
    };
    let candidate = Connection {
        base_url: input.base_url.clone(),
        flavour: flavour_of(&input.flavour),
        email: input.email.clone(),
        token,
    };
    let check = check_connection(&context.http, &candidate, None, None).await;
    if let Some(problem) = failed_step(&check) {
        return Ok(json!({ "ok": false, "problem": problem }));
    }
    let now = context.writer.now();
    let name = js_trim(&input.name).to_owned();
    let id = match &existing {
        Some(site) => {
            context.writer.write(|transaction| {
                if name.is_empty() {
                    transaction.execute(
                        "UPDATE jira_connections SET base_url = ?1, flavour = ?2, email = ?3, updated_at = ?4 WHERE id = ?5",
                        rusqlite::params![input.base_url, input.flavour, input.email, now, site.id],
                    )
                } else {
                    transaction.execute(
                        "UPDATE jira_connections SET name = ?1, base_url = ?2, flavour = ?3, email = ?4, updated_at = ?5 WHERE id = ?6",
                        rusqlite::params![name, input.base_url, input.flavour, input.email, now, site.id],
                    )
                }
            })?;
            site.id.clone()
        }
        None => {
            let id = context.writer.new_id();
            let name = if name.is_empty() {
                default_connection_name(&input.base_url)
            } else {
                name
            };
            context.writer.write(|transaction| {
                transaction.execute(
                    "INSERT INTO jira_connections (id, name, base_url, flavour, email, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    rusqlite::params![id, name, input.base_url, input.flavour, input.email, now],
                )
            })?;
            id
        }
    };
    if let Some(token) = &typed
        && let Err(reason) = context.credentials.store(&id, token)?
    {
        return Ok(json!({ "ok": false, "problem": reason }));
    }
    let mut answer = Map::new();
    answer.insert("ok".into(), Value::Bool(true));
    if let Some(site) = site(context.writer, &id)? {
        answer.insert("connection".into(), view(context, &site)?);
    }
    answer.insert("problem".into(), Value::Null);
    Ok(Value::Object(answer))
}

/// `removeJiraConnection`: refused while a project uses it; otherwise its token, the bindings'
/// mention of it and the site, gone.
fn remove(context: &Context<'_>, id: &str) -> Answer {
    let Some(site) = site(context.writer, id)? else {
        return Ok(json!({ "ok": true, "problem": null }));
    };
    let users = projects_using(context.writer, &site.id)?;
    if !users.is_empty() {
        let names: Vec<&str> = users.iter().map(|(_, name)| name.as_str()).collect();
        return Ok(json!({
            "ok": false,
            "problem": format!(
                "{} project(s) use {} — {}. Disconnect them first.",
                users.len(),
                site.name,
                names.join(", ")
            ),
        }));
    }
    context.credentials.clear(&site.id)?;
    let now = context.writer.now();
    context.writer.write(|transaction| {
        // `deleteJiraConnection`: the bindings naming it keep everything else, bound to nothing.
        for (binding_id, _, mut config) in
            bindings(transaction).map_err(eo_core::core::jobs::rows::broken)?
        {
            if config.get("connectionId").and_then(Value::as_str) != Some(site.id.as_str()) {
                continue;
            }
            config.insert("connectionId".into(), Value::Null);
            let config = eo_core::ported::workspaces::parse_jira_binding(&Value::Object(config))
                .ok_or_else(|| {
                    eo_core::core::jobs::rows::broken(
                        "ZodError: the binding is refused by JiraBindingConfigSchema",
                    )
                })?;
            transaction.execute(
                "UPDATE connector_bindings SET config = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![Value::Object(config).to_string(), now, binding_id],
            )?;
        }
        transaction.execute("DELETE FROM jira_connections WHERE id = ?1", [&site.id])
    })?;
    Ok(json!({ "ok": true, "problem": null }))
}

/// `jira:connect`'s request.
struct Connect {
    repository_id: String,
    connection_id: String,
    project_key: String,
    feature_issue_type: String,
    story_issue_type: String,
}

/// `connectJira`: the site's token proved against the project before the binding is written.
async fn connect(context: &Context<'_>, input: Connect) -> Answer {
    let project = match project_for(context.writer, &input.repository_id)? {
        Ok(project) => project,
        Err(problem) => return Ok(json!({ "ok": false, "problem": problem })),
    };
    let Some(site) = site(context.writer, &input.connection_id)? else {
        return Ok(json!({ "ok": false, "problem": "That Jira connection no longer exists." }));
    };
    let Some(token) = context.credentials.read(&site.id)? else {
        return Ok(json!({
            "ok": false,
            "problem": format!(
                "{} has no stored token on this machine. Reconnect it under Jira connections.",
                site.name
            ),
        }));
    };
    let check = check_connection(
        &context.http,
        &site.client(token),
        Some(&input.project_key),
        Some(&input.feature_issue_type),
    )
    .await;
    if let Some(problem) = failed_step(&check) {
        return Ok(json!({ "ok": false, "problem": problem }));
    }
    let mut patch = Map::new();
    patch.insert("connectionId".into(), Value::String(site.id));
    patch.insert("projectKey".into(), Value::String(input.project_key));
    patch.insert(
        "featureIssueType".into(),
        Value::String(input.feature_issue_type),
    );
    patch.insert(
        "storyIssueType".into(),
        Value::String(input.story_issue_type),
    );
    bound::save_binding(context.writer, &project, patch)?;
    context.store.push("config:changed", json!({}));
    Ok(json!({ "ok": true, "problem": null }))
}

/// `disconnectJira`: the binding gone, and the token with it where no other project uses the
/// site.
fn disconnect(context: &Context<'_>, repository_id: &str) -> Answer {
    let Ok(project) = project_for(context.writer, repository_id)? else {
        return Ok(json!({ "ok": false }));
    };
    let Some(config) = binding(context.writer, &project)? else {
        context.store.push("config:changed", json!({}));
        return Ok(json!({ "ok": true }));
    };
    if let Some(site) = config
        .get("connectionId")
        .and_then(Value::as_str)
        .filter(|site| !site.is_empty())
        && projects_using(context.writer, site)?
            .iter()
            .all(|(other, _)| *other == project)
    {
        context.credentials.clear(site)?;
    }
    context.writer.write(|transaction| {
        transaction.execute(
            "DELETE FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
            [&project],
        )
    })?;
    context.store.push("config:changed", json!({}));
    Ok(json!({ "ok": true }))
}

/// `testJira`.
async fn test(context: &Context<'_>, repository_id: &str) -> Answer {
    let bound = match bound_for(context, repository_id)? {
        Ok(bound) => bound,
        Err(reason) => {
            return Ok(json!({
                "ok": false,
                "steps": [{ "name": "Configuration", "ok": false, "detail": reason }],
            }));
        }
    };
    let issue_type = bound
        .binding
        .get("featureIssueType")
        .and_then(Value::as_str)
        .unwrap_or("Epic")
        .to_owned();
    Ok(check_connection(
        &context.http,
        &bound.connection,
        Some(&project_key(&bound)),
        Some(&issue_type),
    )
    .await)
}

/// `jiraFields`.
async fn fields(context: &Context<'_>, repository_id: &str, issue_type: &str) -> Answer {
    let bound = match bound_for(context, repository_id)? {
        Ok(bound) => bound,
        Err(reason) => return Ok(json!({ "fields": [], "problem": reason })),
    };
    Ok(
        match client::create_meta(
            &context.http,
            &bound.connection,
            &project_key(&bound),
            issue_type,
        )
        .await
        {
            Ok(fields) => json!({ "fields": fields, "problem": null }),
            Err(error) => json!({ "fields": [], "problem": error.message }),
        },
    )
}

/// `jiraStatuses`.
async fn statuses(context: &Context<'_>, repository_id: &str) -> Answer {
    let bound = match bound_for(context, repository_id)? {
        Ok(bound) => bound,
        Err(reason) => return Ok(json!({ "statuses": [], "problem": reason })),
    };
    Ok(
        match client::statuses(&context.http, &bound.connection, &project_key(&bound)).await {
            Ok(statuses) => json!({ "statuses": statuses, "problem": null }),
            Err(error) => json!({ "statuses": [], "problem": error.message }),
        },
    )
}

/// `saveJiraConfig`, `saveJiraStatusMap`: the patch on the repository's project's binding.
fn save_patch(context: &Context<'_>, repository_id: &str, patch: Map<String, Value>) -> Answer {
    let project = match project_for(context.writer, repository_id)? {
        Ok(project) => project,
        Err(problem) => return Ok(json!({ "ok": false, "problem": problem })),
    };
    bound::save_binding(context.writer, &project, patch)?;
    context.store.push("config:changed", json!({}));
    Ok(json!({ "ok": true, "problem": null }))
}

/// `saveJiraTransitionFields`: the values for a status whose requirements are already known.
fn save_transition_fields(
    context: &Context<'_>,
    repository_id: &str,
    status: &str,
    values: Map<String, Value>,
) -> Answer {
    let project = match project_for(context.writer, repository_id)? {
        Ok(project) => project,
        Err(problem) => return Ok(json!({ "ok": false, "problem": problem })),
    };
    let mut existing = binding(context.writer, &project)?
        .and_then(|config| {
            config
                .get("transitionFields")
                .and_then(Value::as_object)
                .cloned()
        })
        .unwrap_or_default();
    let Some(Value::Object(mut current)) = existing.get(status).cloned() else {
        return Ok(json!({
            "ok": false,
            "problem": format!("Nothing is known to be required for \"{status}\" yet."),
        }));
    };
    current.insert("values".into(), Value::Object(values));
    existing.insert(status.to_owned(), Value::Object(current));
    let mut patch = Map::new();
    patch.insert("transitionFields".into(), Value::Object(existing));
    bound::save_binding(context.writer, &project, patch)?;
    context.store.push("config:changed", json!({}));
    Ok(json!({ "ok": true, "problem": null }))
}

/// `jiraOutboxView`: one snapshot of the repository's Jira queue.
fn outbox(context: &Context<'_>, repository_id: &str) -> Answer {
    let (pending, failing): (i64, i64) = context.writer.read(|connection| {
        connection.query_row(
            "SELECT count(*), coalesce(sum(attempts > 0), 0) FROM outbox WHERE (workspace_id = ?1 AND channel = 'jira')",
            [repository_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    })?;
    Ok(json!({ "pending": pending, "failing": failing }))
}

/// `searchJira`: a key typed in full is a lookup; anything else is JQL.
async fn search(context: &Context<'_>, repository_id: &str, query: &str) -> Answer {
    let bound = match bound_for(context, repository_id)? {
        Ok(bound) => bound,
        Err(reason) => return Ok(json!({ "issues": [], "problem": reason })),
    };
    let found = if import::looks_like_key(query) {
        client::get_issue(
            &context.http,
            &bound.connection,
            &js_trim(query).to_uppercase(),
        )
        .await
        .map(|issue| vec![issue])
    } else {
        let jql = import::to_jql(&project_key(&bound), query);
        client::search(&context.http, &bound.connection, &jql, 25).await
    };
    Ok(match found {
        Ok(issues) => json!({
            "issues": issues.iter().map(client::Issue::view).collect::<Vec<_>>(),
            "problem": null,
        }),
        Err(error) => json!({ "issues": [], "problem": error.message }),
    })
}

/// `previewJiraIssue`.
async fn preview(context: &Context<'_>, repository_id: &str, key: &str) -> Answer {
    let nothing = |problem: String| json!({ "issue": null, "children": [], "existingItemId": null, "problem": problem });
    let bound = match bound_for(context, repository_id)? {
        Ok(bound) => bound,
        Err(reason) => return Ok(nothing(reason)),
    };
    let existing = || {
        context
            .writer
            .read(|connection| import::find_by_jira_key(connection, key))
    };
    Ok(
        match import::preview(&context.http, &bound.connection, key, existing).await? {
            Ok(mut preview) => {
                preview["problem"] = Value::Null;
                preview
            }
            Err(error) => nothing(error.message),
        },
    )
}

/// The `jira:pull` handler: `pullItem`, and `items:changed` where it brought anything.
async fn pull(context: &Context<'_>, item_id: &str) -> Answer {
    let home =
        eo_core::pack::home().ok_or("the developer pack's Jira has no user data directory here")?;
    let attachments = home.user_data.join("attachments");
    let cwd = std::env::current_dir().unwrap_or_default();
    let writer = context.writer;
    let owe = |owed: Owed| {
        for effect in owed.effects {
            writer.effect(effect);
        }
        if let Some(item) = owed.changed {
            writer.push("items:changed", json!({ "itemId": item }));
        }
    };
    let puller = super::pull::Puller {
        store: super::Rows::Writer(writer),
        writer,
        http: &context.http,
        credentials: &context.credentials,
        attachments: &attachments,
        cwd: &cwd,
        owe: &owe,
    };
    let result = puller.pull_item(item_id).await?;
    if result.comments > 0 || result.edits > 0 || result.attachments > 0 {
        context
            .store
            .push("items:changed", json!({ "itemId": item_id }));
    }
    Ok(json!({
        "comments": result.comments,
        "edits": result.edits,
        "attachments": result.attachments,
        "skippedAttachments": result.skipped,
        "problem": result.problem,
    }))
}

/// The `jira:import` request.
struct Import {
    repository_id: String,
    key: String,
    mode: import::Mode,
    target_project_id: Option<String>,
}

/// `importJiraIssue`: the issue read again and imported to the window's project, each item's
/// files brought in, the note where the repository it lands on is not connected, and the
/// supervisor nudged; anything thrown on the way is the answer's `problem`.
async fn import_issue(context: &Context<'_>, input: &Import) -> Answer {
    let refused = |problem: String| json!({ "itemId": null, "storyCount": 0, "alreadyImported": false, "problem": problem });
    let bound = match bound_for(context, &input.repository_id)? {
        Ok(bound) => bound,
        Err(reason) => return Ok(refused(reason)),
    };
    Ok(match imported(context, &bound, input).await {
        Ok(answer) => answer,
        Err(problem) => refused(problem),
    })
}

/// The `try` of `importJiraIssue`.
async fn imported(context: &Context<'_>, bound: &bound::Bound, input: &Import) -> Answer {
    let (issue, children) = import::read(&context.http, &bound.connection, &input.key)
        .await
        .map_err(|error| error.message)?;
    let target = input
        .target_project_id
        .clone()
        .unwrap_or_else(|| input.repository_id.clone());
    let project_id = eo_core::core::channels::commands::active_project_id(context.store)
        .map_err(|thrown| thrown.0)?;
    let result = import::import_issue(
        context.store,
        &issue,
        &children,
        input.mode,
        &target,
        &project_id,
    )?;

    // Committed before any file is fetched: a flaky or oversized file cannot roll the item back,
    // and its problem is said while its siblings stay attached.
    let mut problems: Vec<String> = Vec::new();
    let home =
        eo_core::pack::home().ok_or("the developer pack's Jira has no user data directory here")?;
    let attachments = home.user_data.join("attachments");
    let cwd = std::env::current_dir().unwrap_or_default();
    let writer = context.writer;
    let owe = |owed: Owed| {
        for effect in owed.effects {
            writer.effect(effect);
        }
        if let Some(item) = owed.changed {
            writer.push("items:changed", json!({ "itemId": item }));
        }
    };
    let puller = super::pull::Puller {
        store: super::Rows::Writer(writer),
        writer,
        http: &context.http,
        credentials: &context.credentials,
        attachments: &attachments,
        cwd: &cwd,
        owe: &owe,
    };
    let targets = std::iter::once((&result.item_id, Some(&issue))).chain(
        result
            .story_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id, children.get(index))),
    );
    for (item_id, issue) in targets {
        let item = writer.read(|connection| super::pull::get_item(connection, item_id))?;
        let (Some(item), Some(issue)) = (item, issue) else {
            continue;
        };
        // An item already imported may since have had its sync switched off (EO-122): its files
        // are left alone, and that is said rather than skipped in silence.
        if !item.jira.sync {
            problems.push(format!(
                "{}: {} has Jira sync switched off, so its files were left alone.",
                issue.key_text(),
                item.key
            ));
            continue;
        }
        match puller.sync_attachments(bound, &item).await {
            Ok(pulled) => problems.extend(pulled.problems),
            Err(error) => problems.push(format!("{}: {error}", issue.key_text())),
        }
    }

    // A repository on another project answers to that project's binding, which may be none: the
    // item keeps its key and link, but its status will not travel back, and the thread says so.
    let connected = match project_for(writer, &target)? {
        Ok(project) => match binding(writer, &project)? {
            Some(binding) => bound::is_bound(&binding),
            None => false,
        },
        Err(_) => false,
    };
    if !result.already_imported && !connected {
        eo_core::core::store::comments::post_comment(
            context.store,
            &json!({
                "itemId": result.item_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!(
                    "{} stays linked, but this repository is not connected to Jira, so EO will not mirror the status back. Connect it in Settings if you want that.",
                    input.key
                ),
            }),
        )
        .map_err(|thrown| thrown.0)?;
    }

    // Imported stories are dispatchable at once, and waiting out the tick would make a
    // deliberate action feel broken.
    writer.effect(json!({ "kind": "stateChanged", "promptly": false }));

    Ok(json!({
        "itemId": result.item_id,
        "storyCount": result.story_ids.len(),
        "alreadyImported": result.already_imported,
        "problem": if problems.is_empty() { Value::Null } else { json!(problems.join("\n")) },
    }))
}

// ── The requests, as the contract's zod schemas parse them ─────────

/// One request object's fields, and the issues found reading them, in the schema's order.
struct Fields<'a> {
    fields: &'a Map<String, Value>,
    issues: Vec<String>,
}

impl<'a> Fields<'a> {
    fn of(payload: Option<&'a Value>) -> Result<Self, Vec<String>> {
        Ok(Self {
            fields: object(payload)?,
            issues: Vec::new(),
        })
    }

    fn fail(&mut self, issue: String) -> Option<String> {
        self.issues.push(issue);
        None
    }

    /// `z.string()`, with `.default(d)` where `default` is one, and `.min(1)` where `min` says.
    fn string(&mut self, key: &str, default: Option<&str>, min: bool) -> Option<String> {
        match (self.fields.get(key), default) {
            (None, Some(default)) => Some(default.to_owned()),
            (Some(Value::String(text)), _) if min && text.is_empty() => {
                self.fail("Too small: expected string to have >=1 characters".into())
            }
            (Some(Value::String(text)), _) => Some(text.clone()),
            (other, _) => self.fail(expected("string", other)),
        }
    }

    /// `z.string().optional()`.
    fn optional(&mut self, key: &str) -> Option<Option<String>> {
        match self.fields.get(key) {
            None => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            other => {
                self.issues.push(expected("string", other));
                None
            }
        }
    }

    /// `z.string().nullable().default(null)`.
    fn nullable(&mut self, key: &str) -> Option<Option<String>> {
        match self.fields.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            other => {
                self.issues.push(expected("string", other));
                None
            }
        }
    }

    fn boolean(&mut self, key: &str) -> Option<bool> {
        match self.fields.get(key) {
            Some(Value::Bool(value)) => Some(*value),
            other => {
                self.issues.push(expected("boolean", other));
                None
            }
        }
    }

    /// `z.enum(options)`.
    fn option(&mut self, key: &str, options: &[&str]) -> Option<String> {
        match self.fields.get(key) {
            Some(Value::String(text)) if options.contains(&text.as_str()) => Some(text.clone()),
            _ => {
                let quoted: Vec<String> = options
                    .iter()
                    .map(|option| format!("\"{option}\""))
                    .collect();
                self.fail(format!(
                    "Invalid option: expected one of {}",
                    quoted.join("|")
                ))
            }
        }
    }

    /// `z.record(z.string(), z.unknown())`, or of strings where `strings` says.
    fn record(&mut self, key: &str, strings: bool) -> Option<Map<String, Value>> {
        match self.fields.get(key) {
            Some(Value::Object(record)) => {
                let mut whole = true;
                for value in record.values() {
                    if strings && !value.is_string() {
                        self.issues.push(expected("string", Some(value)));
                        whole = false;
                    }
                }
                whole.then(|| record.clone())
            }
            other => {
                self.issues.push(expected("record", other));
                None
            }
        }
    }

    fn done<T>(self, value: Option<T>) -> Result<T, Vec<String>> {
        match value {
            Some(value) if self.issues.is_empty() => Ok(value),
            _ => Err(self.issues),
        }
    }
}

/// A request naming only a repository (`{ repositoryId: z.string() }`) or an id.
fn one(payload: Option<&Value>, key: &str) -> Result<String, Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let value = fields.string(key, None, false);
    fields.done(value)
}

fn two(
    payload: Option<&Value>,
    first: &str,
    second: &str,
) -> Result<(String, String), Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let a = fields.string(first, None, false);
    let b = fields.string(second, None, false);
    fields.done(a.zip(b))
}

fn import_input(payload: Option<&Value>) -> Result<Import, Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let repository_id = fields.string("repositoryId", None, false);
    let key = fields.string("key", None, false);
    let mode = fields.option("mode", &import::Mode::OPTIONS);
    let target_project_id = fields.optional("targetProjectId");
    let parsed = (|| {
        Some(Import {
            repository_id: repository_id?,
            key: key?,
            mode: import::Mode::of(&mode?)?,
            target_project_id: target_project_id?,
        })
    })();
    fields.done(parsed)
}

fn save_input(payload: Option<&Value>) -> Result<Save, Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let id = fields.optional("id");
    let name = fields.string("name", Some(""), false);
    let base_url = fields.string("baseUrl", None, true);
    let flavour = fields.option("flavour", &["cloud", "datacenter"]);
    let email = fields.nullable("email");
    let token = fields.optional("token");
    let parsed = (|| {
        Some(Save {
            id: id?,
            name: name?,
            base_url: base_url?,
            flavour: flavour?,
            email: email?,
            token: token?,
        })
    })();
    fields.done(parsed)
}

fn connect_input(payload: Option<&Value>) -> Result<Connect, Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let repository_id = fields.string("repositoryId", None, false);
    let connection_id = fields.string("connectionId", None, false);
    let project_key = fields.string("projectKey", None, true);
    let feature = fields.string("featureIssueType", Some("Epic"), false);
    let story = fields.string("storyIssueType", Some("Story"), false);
    let parsed = (|| {
        Some(Connect {
            repository_id: repository_id?,
            connection_id: connection_id?,
            project_key: project_key?,
            feature_issue_type: feature?,
            story_issue_type: story?,
        })
    })();
    fields.done(parsed)
}

/// `jira:saveConfig`'s request: the repository and its patch, in the binding's words.
fn save_config_input(payload: Option<&Value>) -> Result<(String, Map<String, Value>), Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let repository_id = fields.string("repositoryId", None, false);
    let record = fields.record("fields", false);
    let by_default = fields.boolean("createByDefault");
    let feature = fields.string("featureIssueType", None, true);
    let story = fields.string("storyIssueType", None, true);
    let parsed = (|| {
        let mut patch = Map::new();
        patch.insert("fields".into(), Value::Object(record?));
        patch.insert("createByDefault".into(), Value::Bool(by_default?));
        patch.insert("featureIssueType".into(), Value::String(feature?));
        patch.insert("storyIssueType".into(), Value::String(story?));
        Some((repository_id?, patch))
    })();
    fields.done(parsed)
}

fn status_map_input(payload: Option<&Value>) -> Result<(String, Map<String, Value>), Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let repository_id = fields.string("repositoryId", None, false);
    let map = fields.record("statusMap", true);
    fields.done(repository_id.zip(map))
}

fn transition_fields_input(
    payload: Option<&Value>,
) -> Result<(String, String, Map<String, Value>), Vec<String>> {
    let mut fields = Fields::of(payload)?;
    let repository_id = fields.string("repositoryId", None, false);
    let status = fields.string("status", None, false);
    let values = fields.record("values", false);
    let parsed = (|| Some((repository_id?, status?, values?)))();
    fields.done(parsed)
}

/// `channel`'s answer to `payload` in the `IpcResult` envelope, or `None` for a channel that is
/// not this module's.
pub async fn answer(store: &Store, channel: &str, payload: Option<&Value>) -> Option<Value> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    let made = (|| -> Result<Context<'_>, String> {
        Ok(Context {
            writer: store.writer(),
            store,
            credentials: credentials()?,
            http: http()?,
        })
    })();
    let context = match made {
        Ok(context) => context,
        Err(error) => {
            eprintln!("[eo-core] {channel} could not be answered: {error}");
            return Some(json!({ "ok": false, "error": { "message": "Internal error" } }));
        }
    };
    macro_rules! parsed {
        ($input:expr) => {
            match $input {
                Ok(input) => input,
                Err(issues) => return Some(refused(channel, issues)),
            }
        };
    }
    let answered = match channel {
        "jiraConnections:list" => {
            parsed!(eo_core::ported::check_void(payload));
            list(&context)
        }
        "jiraConnections:save" => {
            let input = parsed!(save_input(payload));
            let answered = save(&context, input).await;
            if matches!(&answered, Ok(result) if result["ok"] == true) {
                store.push("config:changed", json!({}));
            }
            answered
        }
        "jiraConnections:remove" => {
            let id = parsed!(one(payload, "id"));
            let answered = remove(&context, &id);
            if matches!(&answered, Ok(result) if result["ok"] == true) {
                store.push("config:changed", json!({}));
            }
            answered
        }
        "jira:connect" => connect(&context, parsed!(connect_input(payload))).await,
        "jira:disconnect" => disconnect(&context, &parsed!(one(payload, "repositoryId"))),
        "jira:test" => test(&context, &parsed!(one(payload, "repositoryId"))).await,
        "jira:fields" => {
            let (repository, issue_type) = parsed!(two(payload, "repositoryId", "issueType"));
            fields(&context, &repository, &issue_type).await
        }
        "jira:saveConfig" => {
            let (repository, patch) = parsed!(save_config_input(payload));
            save_patch(&context, &repository, patch)
        }
        "jira:statuses" => statuses(&context, &parsed!(one(payload, "repositoryId"))).await,
        "jira:saveStatusMap" => {
            let (repository, map) = parsed!(status_map_input(payload));
            let mut patch = Map::new();
            patch.insert("statusMap".into(), Value::Object(map));
            save_patch(&context, &repository, patch)
        }
        "jira:saveTransitionFields" => {
            let (repository, status, values) = parsed!(transition_fields_input(payload));
            save_transition_fields(&context, &repository, &status, values)
        }
        "jira:outbox" => outbox(&context, &parsed!(one(payload, "repositoryId"))),
        "jira:search" => {
            let (repository, query) = parsed!(two(payload, "repositoryId", "query"));
            search(&context, &repository, &query).await
        }
        "jira:preview" => {
            let (repository, key) = parsed!(two(payload, "repositoryId", "key"));
            preview(&context, &repository, &key).await
        }
        "jira:import" => {
            let input = parsed!(import_input(payload));
            let answered = import_issue(&context, &input).await;
            if let Ok(result) = &answered
                && let Some(item) = result["itemId"].as_str()
            {
                store.push("items:changed", json!({ "itemId": item }));
            }
            answered
        }
        "jira:pull" => pull(&context, &parsed!(one(payload, "itemId"))).await,
        _ => return None,
    };
    Some(match answered {
        Ok(data) => ok(data),
        Err(thrown) => {
            eprintln!("[eo-core] {channel} could not be answered: {thrown}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    })
}

/// `Pack::answer_channel` for the Jira channels.
pub fn answer_channel(
    store: &Rc<Store>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<eo_core::core::supervisor::seams::LocalFuture<Value>> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    let store = Rc::clone(store);
    let channel = channel.to_owned();
    let payload = payload.cloned();
    Some(Box::pin(async move {
        answer(&store, &channel, payload.as_ref())
            .await
            .unwrap_or(Value::Null)
    }))
}

/// `items.deleteJiraComment` (`itemWorkDoors`' comment-sized Jira door, W8 C2): one comment
/// deleted from the item's issue through its project's connection, or why not.
pub async fn delete_jira_comment(
    store: &Store,
    project_id: &str,
    jira_key: &str,
    jira_comment_id: &str,
) -> Answer {
    let credentials = credentials()?;
    let http = http()?;
    let bound = store
        .writer()
        .read(|connection| Ok(bound::jira_for(connection, &credentials, project_id)))??;
    let bound = match bound {
        Ok(bound) => bound,
        Err(reason) => return Ok(json!({ "outcome": "unconnected", "problem": reason })),
    };
    Ok(
        match client::delete_comment(&http, &bound.connection, jira_key, jira_comment_id).await {
            Ok(()) => json!({ "outcome": "deleted" }),
            Err(error) => json!({ "outcome": "failed", "problem": error.message }),
        },
    )
}

/// `items.deleteJiraIssue` (`itemWorkDoors`' Jira door): the issue deleted through its project's
/// connection, or why not.
pub async fn delete_jira_issue(store: &Store, project_id: &str, jira_key: &str) -> Answer {
    let credentials = credentials()?;
    let http = http()?;
    let bound = store
        .writer()
        .read(|connection| Ok(bound::jira_for(connection, &credentials, project_id)))??;
    let bound = match bound {
        Ok(bound) => bound,
        Err(reason) => return Ok(json!({ "outcome": "unconnected", "problem": reason })),
    };
    Ok(
        match client::delete_issue(&http, &bound.connection, jira_key).await {
            Ok(()) => json!({ "outcome": "deleted" }),
            Err(error) => json!({ "outcome": "failed", "problem": error.message }),
        },
    )
}
