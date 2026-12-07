//! The organisation's policy, as a device takes it (EO-328, ARCHITECTURE.md, "Policy"):
//! `policy/policy.ts`'s `readPolicy`/`writePolicy`/`forgetPolicy`, `policy/sync.ts`'s
//! `syncPolicy` and its rate limit (`createPolicySync`), and `mcpServersRepo.ts`'s
//! `applyPublishedMcpServers`, which makes this machine's catalogue hold what was published.
//!
//! Taken on the device record's tick, after the drain and never instead of it, and only while
//! the machine is linked: there is nobody to ask otherwise. A poll is rate-limited to once a
//! minute; a push (`published`) is the record saying something changed, and is never dropped.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::remote_record::RecordTransport;
use super::session::{POLICY_KEY, SessionStore};
use crate::core::providers::secrets::{
    clear_organisation_secret, list_organisation_secret_names, replace_organisation_secrets,
};
use crate::core::repo::settings::{get_setting, set_setting};
use crate::core::store::sql::{bind, bound, first, json_text};
use crate::core::store::{Outcome, Store};

/// `POLICY_SYNC_INTERVAL_MS`.
pub const POLICY_SYNC_INTERVAL_MS: i64 = 60_000;

/// `ORGANISATION_SECRETS_PATH` (`packages/core`): the one route that is not a channel.
pub const ORGANISATION_SECRETS_PATH: &str = "/organisation-secrets";

/// `NO_POLICY`.
pub fn no_policy() -> Value {
    json!({
        "allowedBackends": null,
        "perPersonDailyBudgetCents": null,
        "mcpServers": [],
        "secretNames": [],
        "publishedAt": null,
        "publishedBy": null,
    })
}

/// `OrganisationPolicySchema.safeParse(stored)`: the policy in the schema's order, each absent
/// member its default, or `None` where one does not parse. (A published server is kept as the
/// record sent it rather than parsed member by member.)
fn parse_policy(stored: &Value) -> Option<Value> {
    let fields = stored.as_object()?;
    let strings = |value: &Value| {
        value
            .as_array()
            .is_some_and(|list| list.iter().all(Value::is_string))
    };
    let mut out = Map::new();
    let allowed = fields
        .get("allowedBackends")
        .cloned()
        .unwrap_or(Value::Null);
    if !(allowed.is_null() || strings(&allowed)) {
        return None;
    }
    out.insert("allowedBackends".into(), allowed);
    let budget = fields
        .get("perPersonDailyBudgetCents")
        .cloned()
        .unwrap_or(Value::Null);
    if !(budget.is_null()
        || budget
            .as_f64()
            .is_some_and(|n| n >= 0.0 && n.fract() == 0.0))
    {
        return None;
    }
    out.insert("perPersonDailyBudgetCents".into(), budget);
    let servers = fields.get("mcpServers").cloned().unwrap_or(json!([]));
    if !servers.is_array() {
        return None;
    }
    out.insert("mcpServers".into(), servers);
    let names = fields.get("secretNames").cloned().unwrap_or(json!([]));
    if !strings(&names) {
        return None;
    }
    out.insert("secretNames".into(), names);
    let at = fields.get("publishedAt").cloned().unwrap_or(Value::Null);
    if !(at.is_null() || at.is_number()) {
        return None;
    }
    out.insert("publishedAt".into(), at);
    let by = fields.get("publishedBy").cloned().unwrap_or(Value::Null);
    if !(by.is_null() || by.is_string()) {
        return None;
    }
    out.insert("publishedBy".into(), by);
    Some(Value::Object(out))
}

/// `readPolicy(db)`: what the organisation last published, or `NO_POLICY`.
pub fn read_policy(db: &Store) -> Outcome<Value> {
    let stored = db.read(|connection| get_setting(connection, POLICY_KEY, &Value::Null))?;
    if stored.is_null() {
        return Ok(no_policy());
    }
    Ok(parse_policy(&stored).unwrap_or_else(no_policy))
}

/// [`read_policy`] on a connection already open (W8 LC-2: `jobs:placement`, on the job
/// scheduler's store).
pub fn read_policy_in(connection: &rusqlite::Connection) -> rusqlite::Result<Value> {
    let stored = get_setting(connection, POLICY_KEY, &Value::Null)?;
    if stored.is_null() {
        return Ok(no_policy());
    }
    Ok(parse_policy(&stored).unwrap_or_else(no_policy))
}

/// `managedServerIds(policy)`.
fn managed_server_ids(policy: &Value) -> Vec<Value> {
    policy["mcpServers"]
        .as_array()
        .map(|servers| servers.iter().map(|server| server["id"].clone()).collect())
        .unwrap_or_default()
}

/// `applyPublishedMcpServers(db, published, previouslyPublished, now)`: each published server
/// written under the record's id, refused where a server of this machine's has its name; what the
/// organisation stopped publishing archived, never deleted (invariant 3).
pub fn apply_published_mcp_servers(
    db: &Store,
    published: &Value,
    previously: &[Value],
    now: i64,
) -> Outcome<Value> {
    let servers = published.as_array().cloned().unwrap_or_default();
    let mut applied = Vec::new();
    let mut refused = Vec::new();
    for server in &servers {
        let name = &server["name"];
        let by_name = db.read(|connection| {
            first(
                connection,
                "SELECT id FROM mcp_servers WHERE mcp_servers.name = ?1",
                &[bind(name)],
            )
        })?;
        if let Some(row) = by_name
            && crate::core::store::sql::js(&row[0]) != server["id"]
        {
            refused.push(json!({
                "name": name,
                "problem": format!(
                    "This machine already has an MCP server called \"{}\", so your organisation's could not be installed. Rename yours, or ask your admin to rename theirs.",
                    super::remote_record::js_text(name)
                ),
            }));
            continue;
        }
        let config = &server["config"];
        let (no_args, no_headers) = (json!([]), json!({}));
        let stdio = config["transport"] == json!("stdio");
        let bearer = !stdio && config["auth"]["kind"] == json!("bearer");
        let values = [
            bind(name),
            bind(&server["description"]),
            bind(&config["transport"]),
            if stdio {
                bind(&config["command"])
            } else {
                rusqlite::types::Value::Null
            },
            json_text(if stdio { &config["args"] } else { &no_args }),
            if stdio {
                rusqlite::types::Value::Null
            } else {
                bind(&config["url"])
            },
            json_text(if stdio {
                &no_headers
            } else {
                &config["headers"]
            }),
            if stdio {
                bound("header")
            } else {
                bind(&config["auth"]["kind"])
            },
            if bearer {
                bind(&config["auth"]["tokenEnvName"])
            } else {
                rusqlite::types::Value::Null
            },
            json_text(&server["envNames"]),
            rusqlite::types::Value::Integer(now),
            bind(&server["id"]),
        ];
        let exists = db.read(|connection| {
            first(
                connection,
                "SELECT id FROM mcp_servers WHERE mcp_servers.id = ?1",
                &[bind(&server["id"])],
            )
        })?;
        db.write(|connection| {
            if exists.is_some() {
                connection.execute(
                    "UPDATE mcp_servers SET name = ?1, description = ?2, transport = ?3, command = ?4, args = ?5, url = ?6, \
                     headers = ?7, auth_kind = ?8, bearer_token_env_name = ?9, env_names = ?10, updated_at = ?11, \
                     archived_at = NULL WHERE mcp_servers.id = ?12",
                    rusqlite::params_from_iter(values.iter()),
                )?;
            } else {
                connection.execute(
                    "INSERT INTO mcp_servers (id, created_at, enabled, connector, name, description, transport, command, args, url, \
                     headers, auth_kind, bearer_token_env_name, env_names, updated_at, archived_at) \
                     VALUES (?12, ?11, 1, NULL, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL)",
                    rusqlite::params_from_iter(values.iter()),
                )?;
            }
            Ok(())
        })?;
        applied.push(server["id"].clone());
    }
    let mut withdrawn = Vec::new();
    for id in previously {
        if servers.iter().any(|server| &server["id"] == id) {
            continue;
        }
        let archived = db.write(|connection| {
            connection.execute(
                "UPDATE mcp_servers SET archived_at = ?1, updated_at = ?1 WHERE mcp_servers.id = ?2",
                rusqlite::params_from_iter([rusqlite::types::Value::Integer(now), bind(id)]),
            )
        })?;
        if archived > 0 {
            withdrawn.push(id.clone());
        }
    }
    Ok(json!({ "applied": applied, "refused": refused, "withdrawn": withdrawn }))
}

/// `syncPolicy(options)`'s `changed`: whether anything a screen shows moved, or `None` where the
/// record could not be reached.
pub async fn sync_policy(
    db: &Store,
    client: Option<Rc<dyn RecordTransport>>,
    session: &SessionStore,
    address: Option<String>,
) -> Outcome<Option<bool>> {
    let Some(client) = client else {
        return Ok(None);
    };
    let answer = match client.request("policy:get", json!({})).await {
        Ok(answer) => answer,
        Err(_) => return Ok(None),
    };
    if answer["ok"] != json!(true) {
        return Ok(None);
    }
    let policy = answer["data"]["policy"].clone();
    let held = read_policy(db)?;
    let changed = crate::ported::agents_writes::js_stringify(&held)
        != crate::ported::agents_writes::js_stringify(&policy);
    let before = managed_server_ids(&held);
    set_setting(db, POLICY_KEY, &policy)?;
    let servers = apply_published_mcp_servers(db, &policy["mcpServers"], &before, db.now())?;
    for problem in servers["refused"].as_array().cloned().unwrap_or_default() {
        eprintln!(
            "[eo] {}",
            super::remote_record::text_of(&problem, "problem")
        );
    }
    let published: Vec<Value> = policy["secretNames"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for name in list_organisation_secret_names(session.secrets())? {
        if !published.contains(&json!(name)) {
            clear_organisation_secret(session.secrets(), &name)?;
        }
    }
    if published.is_empty() {
        return Ok(Some(changed));
    }
    if let Some(values) = fetch_values(session, address.as_deref()).await {
        replace_organisation_secrets(session.secrets(), &values)?;
    }
    Ok(Some(changed))
}

/// `fetchValues(options, client)`: the organisation's secret values, over the one route that
/// takes the secrets key rather than the device token; none where it could not be had.
async fn fetch_values(session: &SessionStore, address: Option<&str>) -> Option<Map<String, Value>> {
    let key = session.read_secrets_key()?;
    let address = address?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().no_proxy().build().ok()?;
    let response = client
        .get(format!("{address}{ORGANISATION_SECRETS_PATH}"))
        .header("authorization", format!("Bearer {key}"))
        .header("accept", "application/json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body: Value = serde_json::from_slice(&response.bytes().await.ok()?).ok()?;
    let secrets = body.get("secrets")?.as_object()?;
    let mut values = Map::new();
    for (name, value) in secrets {
        if let Value::String(value) = value {
            values.insert(name.clone(), json!(value));
        }
    }
    Some(values)
}

/// `createPolicySync(options)`: the sync, rate-limited to once a minute for a poll.
pub struct PolicySync {
    last: Cell<Option<i64>>,
}

impl Default for PolicySync {
    fn default() -> Self {
        Self {
            last: Cell::new(None),
        }
    }
}

impl PolicySync {
    /// Whether a pass for `reason` at `at` is taken (and, if so, the moment it was).
    pub fn due(&self, reason: &str, at: i64) -> bool {
        if reason == "polling"
            && let Some(last) = self.last.get()
            && at - last < POLICY_SYNC_INTERVAL_MS
        {
            return false;
        }
        self.last.set(Some(at));
        true
    }
}
