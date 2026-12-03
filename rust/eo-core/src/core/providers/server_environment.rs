//! `agentAttachments/serverEnvironment.ts`: the values behind the `${NAME}`s a generated
//! `.mcp.json` refers to (EO-107), read at spawn and never held, for the delivered servers only.
//! The organisation's value for a name wins, and one that cannot be read stops the fallback
//! (`withheld`, EO-328, EO-488); then the server's own secret; then the run's environment
//! variables, only for a name none of the servers filled.

use serde_json::{Map, Value, json};

use super::fingerprint::js_entries;
use super::paths::locale_compare;
use super::seams::ask;
use super::secrets::{SecretRead, SecretsAt, read_mcp_server_secret_entry};
use crate::core::store::Outcome;
use crate::core::unported::Unported;

/// `AttachmentEnvironment`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttachmentEnvironment {
    /// Variable name to value, in the order JavaScript's `Object.fromEntries` keeps.
    pub env: Map<String, Value>,
    /// `{ server, name, reason: "absent" | "unreadable" }`.
    pub unresolved: Vec<Value>,
    pub withheld: Vec<String>,
}

impl AttachmentEnvironment {
    pub fn to_json(&self) -> Value {
        json!({ "env": self.env, "unresolved": self.unresolved, "withheld": self.withheld })
    }
}

/// `organisation(name)`: the organisation's value for a name (EO-328).
pub type OrganisationReader<'a> = dyn Fn(&str) -> Outcome<SecretRead> + 'a;

/// `attachmentEnvironment(db, agentId, secrets, organisation, variables)`.
pub fn attachment_environment(
    unported: &dyn Unported,
    agent_id: &str,
    secrets: SecretsAt<'_>,
    organisation: Option<&OrganisationReader<'_>>,
    variables: &Map<String, Value>,
) -> Outcome<AttachmentEnvironment> {
    let resolved = ask(unported, "resolveAgentAttachments", vec![json!(agent_id)])?;
    let delivered = super::plugin_directory::deliverable_attachments(&resolved);
    let mut servers: Vec<&Value> = delivered["servers"]
        .as_array()
        .map(|servers| servers.iter().collect())
        .unwrap_or_default();
    servers.sort_by(|a, b| {
        locale_compare(
            a["name"].as_str().unwrap_or_default(),
            b["name"].as_str().unwrap_or_default(),
        )
    });
    let mut env: Vec<(String, String)> = Vec::new();
    let has = |env: &[(String, String)], name: &str| env.iter().any(|(key, _)| key == name);
    let mut unresolved: Vec<(String, String, &'static str)> = Vec::new();
    let mut withheld: Vec<String> = Vec::new();
    for server in servers {
        let server_name = server["name"].as_str().unwrap_or_default();
        let server_id = server["id"].as_str().unwrap_or_default();
        for name in server["envNames"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap_or_default();
            if has(&env, name) || withheld.iter().any(|held| held == name) {
                continue;
            }
            let theirs = match organisation {
                Some(read) => read(name)?,
                None => SecretRead::Absent,
            };
            match theirs {
                SecretRead::Value(value) => {
                    env.push((name.to_owned(), value));
                    continue;
                }
                SecretRead::Unreadable => {
                    unresolved.push(("your organisation".into(), name.to_owned(), "unreadable"));
                    withheld.push(name.to_owned());
                    continue;
                }
                SecretRead::Absent => {}
            }
            match read_mcp_server_secret_entry(secrets, server_id, name)? {
                SecretRead::Value(value) => env.push((name.to_owned(), value)),
                read => unresolved.push((server_name.to_owned(), name.to_owned(), read.state())),
            }
        }
    }
    let mut filled: Vec<String> = Vec::new();
    for (_, name, _) in &unresolved {
        if has(&env, name) || withheld.contains(name) || !variables.contains_key(name) {
            continue;
        }
        let value = variables[name].as_str().unwrap_or_default().to_owned();
        env.push((name.clone(), value));
        filled.push(name.clone());
    }
    let env: Map<String, Value> = env
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let env: Map<String, Value> = js_entries(&env)
        .into_iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(AttachmentEnvironment {
        env,
        unresolved: unresolved
            .into_iter()
            .filter(|(_, name, _)| !filled.contains(name))
            .map(|(server, name, reason)| json!({ "server": server, "name": name, "reason": reason }))
            .collect(),
        withheld,
    })
}
