//! The Rust port of `packages/core/src/agent-capabilities.ts`: what an agent is allowed to
//! reach, read out of its own config.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so a config the types
//! never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value, json};

/// The full-thread read: an item and every comment on it, unbounded.
pub const THREAD_READ_TOOL: &str = "thread_read";
/// How EO's own tools are addressed once a provider has mounted them.
pub const EO_TOOL_PREFIX: &str = "mcp__eo__";
/// What Claude's spelling puts between the prefix, the server and the tool.
const MCP_NAME_SEPARATOR: &str = "__";
/// How every provider but Codex qualifies a tool by the server it came from.
pub const MCP_TOOL_PREFIX: &str = "mcp__";
// recorded-literal: the constant MEMORY_NOTE_TOOL_NAME from @eo/core
const MEMORY_NOTE_TOOL_NAME: &str = "memory_note";
// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// `config["allowedTools"]` filtered to its strings, or `None` when it is not an array.
fn allowed_of<'v>(config: &'v Js<'_>) -> Result<Option<Vec<&'v Value>>, String> {
    let allowed = config.get("allowedTools")?;
    let Some(json) = allowed.input_json() else {
        return Ok(None);
    };
    Ok(json.as_array().map(|tools| {
        tools
            .iter()
            .filter(|tool| matches!(Js::of(tool).kind(), Kind::String(_)))
            .collect()
    }))
}

/// Port of `allowedToolsOf` (`packages/core/src/agent-capabilities.ts:35`).
pub fn allowed_tools_of(config: Value) -> Result<Value, String> {
    let config = Js::of(&config);
    Ok(allowed_of(&config)?.map_or(Value::Null, |tools| {
        Value::Array(tools.into_iter().cloned().collect())
    }))
}

/// Port of `eoToolName` (`packages/core/src/agent-capabilities.ts:62`).
pub fn eo_tool_name(name: String) -> Result<String, String> {
    Ok(format!("{EO_TOOL_PREFIX}{name}"))
}

/// `grantsTool(config, ...names)` over JS values: `includes` by SameValueZero, which for a list
/// of strings is string equality, and the qualified name through a template literal.
fn grants(config: &Js<'_>, names: &[Js<'_>]) -> Result<bool, String> {
    let Some(allowed) = allowed_of(config)? else {
        return Ok(false);
    };
    let includes = |name: &Js<'_>| allowed.iter().any(|tool| Js::of(tool).strict_eq(name));
    Ok(names.iter().any(|name| {
        let qualified = Value::String(format!("{EO_TOOL_PREFIX}{}", name.to_js_string()));
        includes(name) || includes(&Js::of(&qualified))
    }))
}

/// Port of `grantsTool` (`packages/core/src/agent-capabilities.ts:73`).
///
/// The bindings hand over the first of the rest arguments (every caller passes one name); an
/// absent one is no name at all.
pub fn grants_tool(config: Value, names: Value) -> Result<bool, String> {
    let names = Js::of(&names);
    let names: &[Js<'_>] = if names.is_undefined() {
        &[]
    } else {
        std::slice::from_ref(&names)
    };
    grants(&Js::of(&config), names)
}

/// `agent.config`, then `agent.config[flag] === true`.
fn switched_on<'v>(agent: &'v Js<'_>, flag: &str) -> Result<(Js<'v>, bool), String> {
    let config = agent.get("config")?;
    let on = matches!(config.get(flag)?.kind(), Kind::Bool(true));
    Ok((config, on))
}

fn switch_or_grant(agent: Value, flag: &str, tool: &str) -> Result<bool, String> {
    let agent = Js::of(&agent);
    let (config, on) = switched_on(&agent, flag)?;
    Ok(on || grants(&config, &[Js::owned(Value::from(tool))])?)
}

/// Port of `fullThreadEnabled` (`packages/core/src/agent-capabilities.ts:93`).
pub fn full_thread_enabled(agent: Value) -> Result<bool, String> {
    switch_or_grant(agent, "enableFullThread", THREAD_READ_TOOL)
}

/// Port of `commentToolEnabled` (`packages/core/src/agent-capabilities.ts:99`).
pub fn comment_tool_enabled(agent: Value) -> Result<bool, String> {
    switch_or_grant(agent, "enableCommentTool", "comment")
}

/// Port of `memoryNoteEnabled` (`packages/core/src/agent-capabilities.ts:110`).
pub fn memory_note_enabled(agent: Value) -> Result<bool, String> {
    let agent = Js::of(&agent);
    grants(
        &agent.get("config")?,
        &[Js::owned(Value::from(MEMORY_NOTE_TOOL_NAME))],
    )
}

/// A string's UTF-16 code unit as a JSON value: a lone surrogate as its marker.
fn unit_value(unit: u16) -> Value {
    match String::from_utf16(&[unit]) {
        Ok(s) => Value::String(s),
        Err(_) => json!({ "$utf16": [unit] }),
    }
}

/// `{ ...value }`: an object's own keys, a string's or an array's indexes, nothing for the rest.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| (i.to_string(), unit_value(*unit)))
            .collect(),
        _ => Map::new(),
    }
}

/// Port of `withMemoryNoteGrant` (`packages/core/src/agent-capabilities.ts:131`).
pub fn with_memory_note_grant(config: Value) -> Result<Value, String> {
    let js = Js::of(&config);
    if grants(&js, &[Js::owned(Value::from(MEMORY_NOTE_TOOL_NAME))])? {
        return Ok(config);
    }
    let allowed = js.get("allowedTools")?;
    let grant = Value::String(format!("{EO_TOOL_PREFIX}{MEMORY_NOTE_TOOL_NAME}"));
    let tools = match allowed.kind() {
        Kind::Undefined => vec![grant],
        Kind::Array(a) => a.iter().cloned().chain([grant]).collect(),
        _ => return Ok(config),
    };
    let mut out = spread(&js);
    out.insert("allowedTools".into(), Value::Array(tools));
    Ok(Value::Object(out))
}

/// Port of `configToolsEnabled` (`packages/core/src/agent-capabilities.ts:140`).
pub fn config_tools_enabled(agent: Value) -> Result<bool, String> {
    let agent = Js::of(&agent);
    let (config, on) = switched_on(&agent, "enableConfigTools")?;
    if on {
        return Ok(true);
    }
    let Some(allowed) = allowed_of(&config)? else {
        return Ok(false);
    };
    Ok(allowed.iter().any(|tool| {
        let tool = Js::of(tool).as_string().unwrap_or_default();
        tool.starts_with("mcp__eo__pipeline_")
            || tool.starts_with("mcp__eo__agent")
            || tool == "mcp__eo__runtimes_list"
    }))
}

/// Port of `grantsAdminServer` (`packages/core/src/agent-capabilities.ts:186`).
fn grants_admin_server(tool: &str) -> bool {
    if tool == ADMIN_MCP_SERVER_NAME
        || tool.starts_with(&format!("{ADMIN_MCP_SERVER_NAME}{MCP_NAME_SEPARATOR}"))
    {
        return true;
    }
    tool_id(tool, &[ADMIN_MCP_SERVER_NAME])
        .is_some_and(|(server, _)| server == ADMIN_MCP_SERVER_NAME)
}

/// `mcpToolId` as server and tool. Prefixes are matched whole, so byte offsets and UTF-16
/// offsets cut the string at the same place.
fn tool_id<'n>(name: &'n str, known_servers: &[&str]) -> Option<(&'n str, Option<&'n str>)> {
    if let Some(rest) = name.strip_prefix(MCP_TOOL_PREFIX) {
        if rest.is_empty() {
            return None;
        }
        // Longest first (by UTF-16 length, a stable sort), so `slack__prod` wins over `slack`.
        let mut known = known_servers.to_vec();
        known.sort_by_key(|server| std::cmp::Reverse(server.encode_utf16().count()));
        for server in known {
            if rest == server {
                return Some((&rest[..server.len()], None));
            }
            if let Some(tool) = rest
                .strip_prefix(server)
                .and_then(|after| after.strip_prefix(MCP_NAME_SEPARATOR))
            {
                return Some((&rest[..server.len()], Some(tool)));
            }
        }
        return Some(match rest.split_once(MCP_NAME_SEPARATOR) {
            None => (rest, None),
            Some((server, tool)) => (server, Some(tool)),
        });
    }
    let (server, tool) = name.split_once('/')?;
    if server.is_empty() {
        return None;
    }
    Some((server, (!tool.is_empty()).then_some(tool)))
}

/// Port of `mcpToolId` (`packages/core/src/agent-capabilities.ts:245`).
pub fn mcp_tool_id(
    name: String,
    known_servers: Option<Vec<String>>,
) -> Result<Option<Value>, String> {
    let known = known_servers.unwrap_or_default();
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    Ok(tool_id(&name, &known).map(|(server, tool)| json!({ "server": server, "tool": tool })))
}

/// Port of `adminToolsEnabled` (`packages/core/src/agent-capabilities.ts:299`).
pub fn admin_tools_enabled(agent: Value) -> Result<bool, String> {
    let agent = Js::of(&agent);
    let config = agent.get("config")?;
    let Some(allowed) = allowed_of(&config)? else {
        return Ok(false);
    };
    Ok(allowed
        .iter()
        .any(|tool| grants_admin_server(&Js::of(tool).as_string().unwrap_or_default())))
}

/// Port of `namesAdminServer` (`packages/core/src/agent-capabilities.ts:319`).
pub fn names_admin_server(allowed: Vec<String>) -> Result<bool, String> {
    Ok(allowed.iter().any(|tool| grants_admin_server(tool)))
}

/// Port of `mcpServersNamedIn` (`packages/core/src/agent-capabilities.ts:348`).
pub fn mcp_servers_named_in(
    allowed: Vec<String>,
    known_servers: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let known = known_servers.unwrap_or_default();
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    let mut found: Vec<String> = Vec::new();
    for tool in &allowed {
        if let Some((server, _)) = tool_id(tool, &known)
            && !found.iter().any(|seen| seen == server)
        {
            found.push(server.to_owned());
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn tool_ids_in_both_spellings() {
        let id = |n: &str, k: &[&str]| mcp_tool_id(n.into(), Some(strs(k))).unwrap();
        assert_eq!(
            id("mcp__eo_admin__do__it", &["eo_admin"]),
            Some(json!({"server": "eo_admin", "tool": "do__it"}))
        );
        assert_eq!(
            id("mcp__slack__prod__list", &["slack", "slack__prod"]),
            Some(json!({"server": "slack__prod", "tool": "list"}))
        );
        assert_eq!(
            id("mcp__slack", &[]),
            Some(json!({"server": "slack", "tool": null}))
        );
        assert_eq!(
            id("eo_admin/x", &[]),
            Some(json!({"server": "eo_admin", "tool": "x"}))
        );
        assert_eq!(
            id("slack/", &[]),
            Some(json!({"server": "slack", "tool": null}))
        );
        assert_eq!(id("/x", &[]), None);
        assert_eq!(id("mcp__", &[]), None);
        assert_eq!(id("Bash", &[]), None);
    }

    #[test]
    fn grants_read_both_spellings() {
        let cfg = json!({ "allowedTools": ["mcp__eo__comment", 3, "thread_read"] });
        assert!(grants_tool(cfg.clone(), json!("comment")).unwrap());
        assert!(grants_tool(cfg.clone(), json!("thread_read")).unwrap());
        assert!(!grants_tool(cfg.clone(), json!("memory_note")).unwrap());
        assert!(!grants_tool(cfg, Js::UNDEFINED.to_value()).unwrap());
        assert!(grants_tool(Value::Null, json!("x")).is_err());
        assert_eq!(
            allowed_tools_of(json!({ "allowedTools": [1, "a"] })).unwrap(),
            json!(["a"])
        );
        assert_eq!(allowed_tools_of(json!({})).unwrap(), Value::Null);
    }

    #[test]
    fn memory_grant_is_appended_and_spreads() {
        assert_eq!(
            with_memory_note_grant(json!({ "a": 1 })).unwrap(),
            json!({ "a": 1, "allowedTools": ["mcp__eo__memory_note"] })
        );
        assert_eq!(
            with_memory_note_grant(json!({ "allowedTools": ["x"] })).unwrap(),
            json!({ "allowedTools": ["x", "mcp__eo__memory_note"] })
        );
        assert_eq!(
            with_memory_note_grant(json!({ "allowedTools": "x" })).unwrap(),
            json!({ "allowedTools": "x" })
        );
        assert_eq!(
            with_memory_note_grant(json!("ab")).unwrap(),
            json!({ "0": "a", "1": "b", "allowedTools": ["mcp__eo__memory_note"] })
        );
        assert!(with_memory_note_grant(Value::Null).is_err());
    }

    #[test]
    fn admin_and_config_tools() {
        assert!(names_admin_server(strs(&["eo_admin__pipeline_save"])).unwrap());
        assert!(names_admin_server(strs(&["eo_admin/view"])).unwrap());
        assert!(!names_admin_server(strs(&["pipeline_save", "mcp__eo_adminx"])).unwrap());
        assert!(
            admin_tools_enabled(json!({ "config": { "allowedTools": ["mcp__eo_admin"] } }))
                .unwrap()
        );
        assert!(
            config_tools_enabled(json!({ "config": { "allowedTools": ["mcp__eo__agents_list"] } }))
                .unwrap()
        );
        assert!(config_tools_enabled(json!({ "config": { "enableConfigTools": true } })).unwrap());
        assert!(full_thread_enabled(json!({ "config": {} })).is_ok_and(|on| !on));
        assert!(comment_tool_enabled(json!({})).is_err());
        assert_eq!(
            mcp_servers_named_in(strs(&["mcp__a__x", "a/y", "Bash", "b/z"]), None).unwrap(),
            strs(&["a", "b"])
        );
    }
}
