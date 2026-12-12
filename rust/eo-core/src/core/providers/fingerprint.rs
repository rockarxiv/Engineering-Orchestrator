//! `agentAttachments/fingerprint.ts`: what an agent has attached, as one canonical string and its
//! SHA-256 — the provider cache's key over the attachments (`providerCacheKey`), the
//! thread-reuse check's (`toolSurfaceVerdict`), and nothing else. Names and `${VAR}` references,
//! never values: a server's row holds no secret, and the hash keeps anything a person typed out
//! of a key besides.
//!
//! The resolver (`resolveAgentAttachments`, `resolveAgentAttachmentsForRun`) is asked through
//! [`Unported`] until it is ported.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::paths::locale_compare;
use super::seams::ask;
use crate::core::store::Outcome;
use crate::core::unported::Unported;

/// `Object.entries(object)`: integer-like keys first, ascending, then the rest as inserted.
pub fn js_entries(object: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |key: &str| -> Option<u32> {
        if key == "0" {
            return Some(0);
        }
        if key.starts_with('0') || key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        key.parse::<u32>().ok().filter(|n| *n < u32::MAX)
    };
    let mut integers: Vec<(u32, (&String, &Value))> = Vec::new();
    let mut rest = Vec::new();
    for (key, value) in object {
        match index(key) {
            Some(n) => integers.push((n, (key, value))),
            None => rest.push((key, value)),
        }
    }
    integers.sort_by_key(|(n, _)| *n);
    integers
        .into_iter()
        .map(|(_, entry)| entry)
        .chain(rest)
        .collect()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn by<'a>(key: &'a str) -> impl Fn(&&Value, &&Value) -> Ordering + 'a {
    move |a, b| locale_compare(text(a, key), text(b, key))
}

fn server_content(server: &Value) -> Value {
    let config = &server["config"];
    let stdio = config["transport"] == "stdio";
    let headers: Vec<Value> = if stdio {
        Vec::new()
    } else {
        let mut entries: Vec<(&String, &Value)> = config["headers"]
            .as_object()
            .map(js_entries)
            .unwrap_or_default();
        entries.sort_by(|(a, _), (b, _)| locale_compare(a, b));
        entries
            .into_iter()
            .map(|(key, value)| json!([key, value]))
            .collect()
    };
    let mut env_names: Vec<&Value> = list(&server["envNames"]).iter().collect();
    // `[...envNames].sort()`: UTF-16 code unit order.
    env_names.sort_by(|a, b| {
        super::paths::code_unit_compare(a.as_str().unwrap_or(""), b.as_str().unwrap_or(""))
    });
    json!({
        "name": server["name"],
        "transport": config["transport"],
        "command": if stdio { config["command"].clone() } else { Value::Null },
        "args": if stdio { config["args"].clone() } else { json!([]) },
        "headers": headers,
        "url": if stdio { Value::Null } else { config["url"].clone() },
        "envNames": env_names,
        "enabled": server["enabled"],
        "archived": !server["archivedAt"].is_null(),
    })
}

fn scope_content(scope: &Value) -> Option<Value> {
    match scope["kind"].as_str() {
        Some("global") => Some(json!(["global"])),
        Some("project") => Some(json!(["project", scope["projectId"]])),
        Some("workspace") => Some(json!(["workspace", scope["workspaceId"]])),
        _ => None,
    }
}

fn skill_content(skill: &Value, with_scope: bool) -> Value {
    let mut content = Map::new();
    if with_scope && let Some(scope) = scope_content(&skill["scope"]) {
        content.insert("scope".into(), scope);
    }
    let mut files: Vec<&Value> = list(&skill["files"]).iter().collect();
    files.sort_by(by("path"));
    for key in ["slug", "name", "description", "body"] {
        content.insert(key.into(), skill[key].clone());
    }
    content.insert(
        "files".into(),
        files
            .into_iter()
            .map(|file| json!([file["path"], file["content"]]))
            .collect(),
    );
    content.insert(
        "disableModelInvocation".into(),
        skill["disableModelInvocation"].clone(),
    );
    content.insert("enabled".into(), skill["enabled"].clone());
    content.insert("archived".into(), json!(!skill["archivedAt"].is_null()));
    Value::Object(content)
}

/// `canonicalAttachments(resolved, { withScopes })`.
pub fn canonical_attachments(resolved: &Value, with_scopes: bool) -> String {
    let mut servers: Vec<&Value> = list(&resolved["servers"]).iter().collect();
    servers.sort_by(by("name"));
    let mut skills: Vec<&Value> = list(&resolved["skills"]).iter().collect();
    skills.sort_by(by("slug"));
    let mut canonical = Map::new();
    canonical.insert(
        "servers".into(),
        servers.into_iter().map(server_content).collect(),
    );
    canonical.insert(
        "skills".into(),
        skills
            .into_iter()
            .map(|skill| skill_content(skill, with_scopes))
            .collect(),
    );
    let mut tools: Vec<&Value> = list(&resolved["cliTools"]).iter().collect();
    if !tools.is_empty() {
        tools.sort_by(by("command"));
        canonical.insert(
            "cliTools".into(),
            tools
                .into_iter()
                .map(|tool| json!({ "command": tool["command"], "description": tool["description"] }))
                .collect(),
        );
    }
    Value::Object(canonical).to_string()
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `fingerprintAttachments(resolved, { withScopes })`.
pub fn fingerprint_attachments(resolved: &Value, with_scopes: bool) -> String {
    sha256_hex(&canonical_attachments(resolved, with_scopes))
}

/// `agentAttachmentsHash(db, agentId, scope)`.
pub fn agent_attachments_hash(
    unported: &dyn Unported,
    agent_id: &str,
    scope: &Value,
) -> Outcome<String> {
    let resolved = ask(
        unported,
        "resolveAgentAttachmentsForRun",
        vec![json!(agent_id), scope.clone()],
    )?;
    Ok(fingerprint_attachments(&resolved, false))
}

/// `agentSurfaceKey(db, agentId)`.
pub fn agent_surface_key(unported: &dyn Unported, agent_id: &str) -> Outcome<String> {
    let resolved = ask(unported, "resolveAgentAttachments", vec![json!(agent_id)])?;
    Ok(fingerprint_attachments(&resolved, true))
}

/// `TOOL_SURFACE_PREFIX`.
pub const TOOL_SURFACE_PREFIX: &str = "tools:";

/// `fingerprintToolSurface(resolved)`: the servers and the CLIs, not the skills (EO-718).
pub fn fingerprint_tool_surface(resolved: &Value) -> String {
    let tools = json!({
        "servers": resolved["servers"],
        "skills": [],
        "cliTools": resolved["cliTools"],
    });
    format!(
        "{TOOL_SURFACE_PREFIX}{}",
        fingerprint_attachments(&tools, false)
    )
}

/// `toolSurfaceVerdict(recorded, resolved)`: `"same" | "changed" | "changed-unsplit"`.
pub fn tool_surface_verdict(recorded: Option<&str>, resolved: &Value) -> &'static str {
    let tools = fingerprint_tool_surface(resolved);
    match recorded {
        None if tools == empty_tool_surface_hash() => "same",
        None => "changed",
        Some(recorded) if recorded.starts_with(TOOL_SURFACE_PREFIX) => {
            if recorded == tools {
                "same"
            } else {
                "changed"
            }
        }
        Some(recorded) if recorded == fingerprint_attachments(resolved, false) => "same",
        Some(_) => "changed-unsplit",
    }
}

/// `agentToolSurfaceVerdict(db, recorded, agentId, scope)`.
pub fn agent_tool_surface_verdict(
    unported: &dyn Unported,
    recorded: Option<&str>,
    agent_id: &str,
    scope: &Value,
) -> Outcome<&'static str> {
    let resolved = ask(
        unported,
        "resolveAgentAttachmentsForRun",
        vec![json!(agent_id), scope.clone()],
    )?;
    Ok(tool_surface_verdict(recorded, &resolved))
}

/// `agentToolSurfaceHash(db, agentId, scope)`.
pub fn agent_tool_surface_hash(
    unported: &dyn Unported,
    agent_id: &str,
    scope: &Value,
) -> Outcome<String> {
    let resolved = ask(
        unported,
        "resolveAgentAttachmentsForRun",
        vec![json!(agent_id), scope.clone()],
    )?;
    Ok(fingerprint_tool_surface(&resolved))
}

fn nothing_attached() -> Value {
    json!({ "servers": [], "skills": [], "cliTools": [] })
}

/// `EMPTY_ATTACHMENTS_HASH`.
pub fn empty_attachments_hash() -> String {
    fingerprint_attachments(&nothing_attached(), false)
}

/// `EMPTY_TOOL_SURFACE_HASH`.
pub fn empty_tool_surface_hash() -> String {
    fingerprint_tool_surface(&nothing_attached())
}
