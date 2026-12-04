//! The Rust port of `packages/core/src/schemas/mcpServers.ts`: what an MCP server a person
//! added may be (EO-104).
//!
//! A faithful translation: the draft is read with JS semantics (`eo_js`), so a field the types
//! never promised throws where the original throws. `connectorSetupProblems`
//! (`schemas/connectors.ts`) and `httpUrlFault` (`schemas/httpUrl.ts`), which
//! `readMcpServerDraft` calls, are ported here with it. The regexes are ASCII classes, spelled
//! out: `RegExp.prototype.test` reads its argument as a string first, so a `null` passes the
//! environment-variable pattern as `"null"`.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt, is_js_whitespace};
use serde_json::{Map, Value, json};

// recorded-literal: the constant RESERVED_MCP_SERVER_NAME from @eo/core
const RESERVED_MCP_SERVER_NAME: &str = "eo";
// recorded-literal: the constant REPOSITORY_MCP_SERVER_NAME from @eo/core
const REPOSITORY_MCP_SERVER_NAME: &str = "repo";
// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// `RESERVED_MCP_SERVER_NAMES`: why a name is EO's rather than a person's.
const RESERVED_MCP_SERVER_NAMES: [(&str, &str); 3] = [
    (
        RESERVED_MCP_SERVER_NAME,
        "is the name of EO's own MCP server, which every agent already has",
    ),
    (
        REPOSITORY_MCP_SERVER_NAME,
        "is the name of the repository intelligence server EO gives an agent whose ticket has an index",
    ),
    (
        ADMIN_MCP_SERVER_NAME,
        "is the name of the administrative server EO serves its own system agent on",
    ),
];

const NOT_AN_ENV_NAME: &str = "is not an environment-variable name: use letters, digits and underscores, not starting with a digit.";

/// `String.prototype.trim`.
fn trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// `expr.trim()`, throwing as V8 does where `expr` is no string.
fn trim_call(value: &Js<'_>, expr: &str) -> Result<String, String> {
    match value.as_string() {
        Some(s) => Ok(trim(&s).to_owned()),
        None => value
            .get("trim")
            .and_then(|_| Err(format!("TypeError: {expr}.trim is not a function"))),
    }
}

/// `(value ?? "").trim()`.
fn trim_or_empty(value: &Js<'_>, expr: &str) -> Result<String, String> {
    if value.is_nullish() {
        return Ok(String::new());
    }
    trim_call(value, &format!("({expr} ?? \"\")"))
}

/// `/^[A-Za-z_][A-Za-z0-9_]*$/.test(String(value))`.
fn env_name_ok(value: &Js<'_>) -> bool {
    let text = value.to_js_string();
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `/^[a-z0-9][a-z0-9_-]*$/.test(name)`.
fn server_name_ok(name: &str) -> bool {
    let lower_or_digit = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut chars = name.chars();
    chars.next().is_some_and(lower_or_digit)
        && chars.all(|c| lower_or_digit(c) || c == '_' || c == '-')
}

/// `/^[A-Za-z0-9!#$%&'*+\-.^_`|~]+$/.test(name)`.
fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

/// SameValueZero, the equality `includes` and `Set` use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

fn contains(list: &[Value], needle: &Js<'_>) -> bool {
    list.iter().any(|v| same_value_zero(&Js::of(v), needle))
}

/// `for (const x of value)`: an array's elements, a string's code points, a `Set`'s values.
/// (After `rust/dag-rs`.)
fn iterate(value: &Js<'_>, expr: &str) -> Result<Vec<Value>, String> {
    match value.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(u) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                )
            })
            .collect()),
        Kind::Object(o) if o.len() == 1 && o.get("$set").is_some_and(Value::is_array) => {
            Ok(o["$set"].as_array().cloned().unwrap_or_default())
        }
        _ => Err(format!("TypeError: {expr} is not iterable")),
    }
}

/// `recv.includes(needle)`, for an array or a string receiver. (From `rust/entryrules-rs`.)
fn includes(recv: &Js<'_>, expr: &str, needle: &Js<'_>) -> Result<bool, String> {
    match recv.kind() {
        Kind::Array(a) => Ok(contains(a, needle)),
        Kind::String(u) => {
            let n: Vec<u16> = needle.to_js_string().encode_utf16().collect();
            Ok(n.is_empty() || u.windows(n.len()).any(|w| w == n.as_slice()))
        }
        Kind::Undefined | Kind::Null => recv.get("includes").map(|_| false),
        _ => Err(format!("TypeError: {expr}.includes is not a function")),
    }
}

/// `list.join(", ")`: `null` and `undefined` as empty.
fn join(list: &[Value]) -> String {
    list.iter()
        .map(|v| {
            let v = Js::of(v);
            if v.is_nullish() {
                String::new()
            } else {
                v.to_js_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `Object.keys(value)`, in JS property order.
fn object_keys(value: &Js<'_>) -> Result<Vec<String>, String> {
    let mut keys: Vec<String> = match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o) => o.keys().cloned().collect(),
        Kind::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        Kind::String(u) => (0..u.len()).map(|i| i.to_string()).collect(),
        Kind::Bool(_) | Kind::Number(_) => Vec::new(),
    };
    keys.sort_by_key(|k| array_index(k).map_or((1, 0), |n| (0, n)));
    Ok(keys)
}

/// What `RESERVED_MCP_SERVER_NAMES[key]` finds on `Object.prototype` for a lower-case key:
/// the `Object` function (no JSON value; `null` is how `JSON.stringify` writes it in an
/// array) and the prototype itself (an empty object).
fn inherited(name: &str) -> Option<Value> {
    match trim(name).to_lowercase().as_str() {
        "constructor" => Some(Value::Null),
        "__proto__" => Some(json!({})),
        _ => None,
    }
}

/// The refusal for a name EO has taken, or `None` when the name is free.
fn reserved_name(name: &str) -> Option<String> {
    let key = trim(name).to_lowercase();
    RESERVED_MCP_SERVER_NAMES
        .iter()
        .find(|(reserved, _)| *reserved == key)
        .map(|(reserved, what)| {
            format!(
                "\"{reserved}\" {what} — a second server by that name would shadow it. Pick another name."
            )
        })
}

/// Port of `reservedMcpServerName` (`packages/core/src/schemas/mcpServers.ts:141`).
pub fn reserved_mcp_server_name(name: String) -> Result<Value, String> {
    Ok(reserved_name(&name).map_or_else(|| inherited(&name).unwrap_or(Value::Null), Value::String))
}

/// Port of `isDeliverableMcpServer` (`packages/core/src/schemas/mcpServers.ts:193`): the value
/// of the `&&` chain, which is `server.enabled` itself where that is falsy.
pub fn is_deliverable_mcp_server(server: Value) -> Result<Value, String> {
    let server = Js::of(&server);
    let enabled = server.get("enabled")?;
    if !enabled.truthy() {
        return Ok(enabled.to_value());
    }
    if !server.get("archivedAt")?.is_null() {
        return Ok(Value::Bool(false));
    }
    let name = trim_call(&server.get("name")?, "name")?;
    Ok(Value::Bool(
        reserved_name(&name).is_none() && inherited(&name).is_none(),
    ))
}

/// `HttpUrlFault`.
enum Fault {
    Empty,
    NoScheme,
    NotHttp(String),
    NoHost,
}

/// Port of `httpUrlFault` (`schemas/httpUrl.ts`): `/^([A-Za-z][A-Za-z0-9+.-]*):\/\//`, then
/// the authority up to the first `/`, `?` or `#`.
fn http_url_fault(url: &str) -> Option<Fault> {
    if url.is_empty() {
        return Some(Fault::Empty);
    }
    let scheme_len = url
        .find(|c: char| !(c.is_ascii_alphanumeric() || "+.-".contains(c)))
        .unwrap_or(url.len());
    if !url.starts_with(|c: char| c.is_ascii_alphabetic()) || !url[scheme_len..].starts_with("://")
    {
        return Some(Fault::NoScheme);
    }
    let protocol = url[..scheme_len].to_ascii_lowercase();
    if protocol != "http" && protocol != "https" {
        return Some(Fault::NotHttp(protocol));
    }
    let rest = &url[scheme_len + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.is_empty().then_some(Fault::NoHost)
}

/// `remoteUrlProblem`: the fault in a person's words.
fn remote_url_problem(url: &str) -> Option<String> {
    Some(match http_url_fault(url)? {
        Fault::Empty => "A remote server needs a URL.".into(),
        Fault::NoScheme => format!(
            "\"{url}\" is not a URL — a remote server's address starts with http:// or https://."
        ),
        Fault::NotHttp(protocol) => {
            format!("A remote server's URL has to be http or https — \"{url}\" is {protocol}.")
        }
        Fault::NoHost => format!("\"{url}\" has no host in it."),
    })
}

/// `oauthUrlProblems` (`schemas/connectors.ts`), the role given both as written and
/// capitalised.
fn oauth_url_problems(url: &Js<'_>, role: &str, capital: &str) -> Result<Vec<String>, String> {
    let trimmed = trim_call(url, "url")?;
    Ok(match http_url_fault(&trimmed) {
        None => vec![],
        Some(Fault::Empty) => vec![format!("An OAuth connector needs {role}.")],
        Some(Fault::NoScheme) => vec![format!(
            "{capital} is not a URL — \"{trimmed}\" has to start with http:// or https://."
        )],
        Some(Fault::NotHttp(protocol)) => vec![format!(
            "{capital} has to be http or https — \"{trimmed}\" is {protocol}."
        )],
        Some(Fault::NoHost) => vec![format!("{capital} has no host in it — \"{trimmed}\".")],
    })
}

/// Port of `connectorSetupProblems` (`schemas/connectors.ts`).
fn connector_setup_problems(setup: &Js<'_>) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    if trim_call(&setup.get("label")?, "setup.label")?.is_empty() {
        problems.push("A connector needs a name to put on its Connect button.".to_owned());
    }
    let mut seen: Vec<Value> = Vec::new();
    for name in iterate(&setup.get("secretNames")?, "setup.secretNames")? {
        let name = Js::of(&name);
        if !env_name_ok(&name) {
            problems.push(format!("\"{}\" {NOT_AN_ENV_NAME}", name.to_js_string()));
            continue;
        }
        if contains(&seen, &name) {
            problems.push(format!(
                "\"{}\" is listed twice — one name holds one value.",
                name.to_js_string()
            ));
        } else {
            seen.push(name.to_value());
        }
    }
    let kind = setup.get("kind")?;
    let label = || -> Result<String, String> { Ok(setup.get("label")?.to_js_string()) };
    if kind.is_str("oauth") {
        let oauth = setup.get("oauth")?;
        if oauth.is_null() {
            problems.push(format!("\"{}\" signs in with OAuth but says nothing about where — it needs an authorize URL, a token URL and a client id.", label()?));
            return Ok(problems);
        }
        problems.extend(oauth_url_problems(
            &oauth.get("authorizeUrl")?,
            "the URL the person is sent to",
            "The URL the person is sent to",
        )?);
        problems.extend(oauth_url_problems(
            &oauth.get("tokenUrl")?,
            "the URL the code is exchanged at",
            "The URL the code is exchanged at",
        )?);
        if trim_call(&oauth.get("clientId")?, "oauth.clientId")?.is_empty() {
            problems.push("An OAuth connector needs a client id.".to_owned());
        }
        let secret_names = setup.get("secretNames")?;
        let token = oauth.get("tokenSecretName")?;
        if !includes(&secret_names, "setup.secretNames", &token)? {
            problems.push(format!(
                "\"{}\" is where the token would be stored, but it is not one of the secrets \"{}\" declares.",
                token.to_js_string(),
                label()?
            ));
        }
        let extra: Vec<Value> = setup
            .get("secretNames")?
            .filter("setup.secretNames", |name| {
                Ok(!name.strict_eq(&oauth.get("tokenSecretName")?))
            })?
            .into_iter()
            .cloned()
            .collect();
        if !extra.is_empty() {
            problems.push(format!(
                "\"{}\" signs in with OAuth, which stores one value — so it cannot also ask for {}. A connector that needs a value somebody types is a `token` connector.",
                label()?,
                join(&extra)
            ));
        }
    } else if kind.is_str("token")
        && setup
            .get("secretNames")?
            .get("length")?
            .strict_eq(&Js::owned(json!(0)))
    {
        problems.push(format!(
            "\"{}\" is connected by pasting a value, but declares no secret to paste it into.",
            label()?
        ));
    } else if kind.is_str("none")
        && gt(
            &setup.get("secretNames")?.get("length")?,
            &Js::owned(json!(0)),
        )
    {
        let names = setup.get("secretNames")?;
        let names = names.array_for("join", "setup.secretNames")?;
        problems.push(format!(
            "\"{}\" has nothing to connect, so it cannot need {} — there would be no button to set them with. Say `token` or `oauth` if it needs a value.",
            label()?,
            join(names)
        ));
    }
    Ok(problems)
}

/// The remote half of `readMcpServerDraft`: problems pushed, and the config where it is
/// well-formed.
fn remote_config(
    draft: &Js<'_>,
    problems: &mut Vec<String>,
    env_names: &mut Vec<Value>,
) -> Result<Option<Value>, String> {
    let url = trim_or_empty(&draft.get("url")?, "draft.url")?;
    let url_problem = remote_url_problem(&url);
    let url_ok = url_problem.is_none();
    problems.extend(url_problem);
    for header_name in object_keys(&draft.get("headers")?)? {
        if !header_name_ok(&header_name) {
            problems.push(format!("\"{header_name}\" is not an HTTP header name."));
        }
    }
    let auth_kind = draft.get("authKind")?;
    let auth = if auth_kind.is_str("bearer") {
        let token = trim_or_empty(
            &draft.get("bearerTokenEnvName")?,
            "draft.bearerTokenEnvName",
        )?;
        if token.is_empty() {
            problems.push("A bearer server needs the name of the environment variable that holds its token — the name, not the token.".to_owned());
            None
        } else if !env_name_ok(&Js::owned(Value::String(token.clone()))) {
            problems.push(format!("\"{token}\" {NOT_AN_ENV_NAME}"));
            None
        } else {
            let token = Value::String(token);
            if !contains(env_names, &Js::of(&token)) {
                env_names.push(token.clone());
            }
            Some(json!({ "kind": "bearer", "tokenEnvName": token }))
        }
    } else {
        Some(json!({ "kind": auth_kind.to_value() }))
    };
    let Some(auth) = auth.filter(|_| url_ok) else {
        return Ok(None);
    };
    let transport = if draft.get("transport")?.is_str("http") {
        "http"
    } else {
        "sse"
    };
    Ok(Some(
        json!({ "transport": transport, "url": url, "headers": draft.get("headers")?.to_value(), "auth": auth }),
    ))
}

/// Port of `readMcpServerDraft` (`packages/core/src/schemas/mcpServers.ts:577`).
pub fn read_mcp_server_draft(draft: Value) -> Result<Value, String> {
    let draft = Js::of(&draft);
    let mut problems: Vec<String> = Vec::new();

    let name = trim_call(&draft.get("name")?, "draft.name")?;
    let reserved = reserved_name(&name);
    // A refusal `Object.prototype` answered with, which is no string: it leads `problems`.
    let lead = inherited(&name).filter(|_| !name.is_empty());
    if name.is_empty() {
        problems.push("A server needs a name.".to_owned());
    } else if let Some(reserved) = reserved {
        problems.push(reserved);
    } else if lead.is_some() {
    } else if !server_name_ok(&name) {
        problems.push(format!("\"{name}\" cannot be a server name: it is the key the model sees in every tool id, so use lowercase letters, digits, hyphens and underscores, starting with a letter or digit."));
    }

    let mut env_names: Vec<Value> = Vec::new();
    for env_name in iterate(&draft.get("envNames")?, "draft.envNames")? {
        let js = Js::of(&env_name);
        if !env_name_ok(&js) {
            problems.push(format!("\"{}\" {NOT_AN_ENV_NAME}", js.to_js_string()));
        } else if contains(&env_names, &js) {
            problems.push(format!(
                "\"{}\" is listed twice — one name holds one value.",
                js.to_js_string()
            ));
        } else {
            env_names.push(env_name);
        }
    }

    let connector = draft.get("connector")?;
    if !connector.is_nullish() {
        problems.extend(connector_setup_problems(&connector)?);
        for name in iterate(&connector.get("secretNames")?, "connector.secretNames")? {
            let js = Js::of(&name);
            if env_name_ok(&js) && !contains(&env_names, &js) {
                env_names.push(name);
            }
        }
    }

    let config = if draft.get("transport")?.is_str("stdio") {
        let command = trim_or_empty(&draft.get("command")?, "draft.command")?;
        if command.is_empty() {
            problems.push("A stdio server needs a command to run.".to_owned());
            None
        } else {
            Some(
                json!({ "transport": "stdio", "command": command, "args": draft.get("args")?.to_value() }),
            )
        }
    } else {
        remote_config(&draft, &mut problems, &mut env_names)?
    };

    let Some(config) = config.filter(|_| problems.is_empty() && lead.is_none()) else {
        let problems = lead
            .into_iter()
            .chain(problems.into_iter().map(Value::String));
        return Ok(json!({ "ok": false, "problems": problems.collect::<Vec<_>>() }));
    };
    let description = draft.get("description")?;
    let description = if description.is_nullish() {
        eo_js::undefined_value()
    } else {
        Value::String(trim_call(&description, "draft.description?")?)
    };
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    out.insert("name".into(), Value::String(name));
    out.insert("description".into(), description);
    out.insert("config".into(), config);
    out.insert("envNames".into(), Value::Array(env_names));
    out.insert("enabled".into(), draft.get("enabled")?.to_value());
    out.insert("connector".into(), connector.to_value());
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(extra: Value) -> Value {
        let mut d = json!({ "name": "linear", "transport": "http", "command": null, "args": [], "url": "https://mcp.linear.app/mcp", "headers": {}, "authKind": "header", "bearerTokenEnvName": null, "envNames": [] });
        if let (Value::Object(d), Value::Object(e)) = (&mut d, extra) {
            d.extend(e);
        }
        d
    }

    #[test]
    fn names_eo_has_taken_are_refused() {
        assert!(
            reserved_mcp_server_name(" EO_Admin ".into())
                .unwrap()
                .as_str()
                .is_some_and(|s| s.starts_with("\"eo_admin\" is the name"))
        );
        assert_eq!(
            reserved_mcp_server_name("github".into()).unwrap(),
            Value::Null
        );
        let server = json!({ "name": "repo", "enabled": true, "archivedAt": null });
        assert_eq!(is_deliverable_mcp_server(server).unwrap(), json!(false));
        let server = json!({ "name": "gh", "enabled": 0, "archivedAt": null });
        assert_eq!(is_deliverable_mcp_server(server).unwrap(), json!(0));
        assert!(is_deliverable_mcp_server(json!({ "enabled": true, "archivedAt": null })).is_err());
        let server = json!({ "name": " Constructor", "enabled": true, "archivedAt": null });
        assert_eq!(is_deliverable_mcp_server(server).unwrap(), json!(false));
        let out = read_mcp_server_draft(json!({ "name": "constructor", "transport": "stdio", "command": "c", "args": [], "headers": {}, "envNames": [] })).unwrap();
        assert_eq!(out, json!({ "ok": false, "problems": [null] }));
    }

    #[test]
    fn urls_are_checked_by_hand() {
        assert!(matches!(http_url_fault(""), Some(Fault::Empty)));
        assert!(matches!(http_url_fault("host"), Some(Fault::NoScheme)));
        assert!(matches!(http_url_fault("1x://h"), Some(Fault::NoScheme)));
        assert!(matches!(http_url_fault("FTP://h"), Some(Fault::NotHttp(p)) if p == "ftp"));
        assert!(matches!(http_url_fault("https://?q"), Some(Fault::NoHost)));
        assert!(http_url_fault("HTTPS://h/x").is_none());
    }

    #[test]
    fn a_draft_narrows_or_says_why() {
        let out = read_mcp_server_draft(draft(json!({ "authKind": "bearer", "bearerTokenEnvName": " T ", "envNames": ["A", null], "description": " d " }))).unwrap();
        assert_eq!(
            out["config"]["auth"],
            json!({ "kind": "bearer", "tokenEnvName": "T" })
        );
        assert_eq!(out["envNames"], json!(["A", null, "T"]));
        assert_eq!(out["description"], json!("d"));
        let out =
            read_mcp_server_draft(draft(json!({ "url": "x", "headers": { "a b": "1" } }))).unwrap();
        assert_eq!(out["problems"].as_array().map(Vec::len), Some(2));
        assert!(read_mcp_server_draft(draft(json!({ "headers": null }))).is_err());
        assert!(read_mcp_server_draft(draft(json!({ "envNames": 3 }))).is_err());
    }

    #[test]
    fn connector_setups_are_checked() {
        let oauth = json!({ "label": "S", "kind": "oauth", "secretNames": ["T", "W", "T"], "oauth": { "authorizeUrl": "", "tokenUrl": "ftp://x", "clientId": " ", "tokenSecretName": "Z" } });
        let problems = connector_setup_problems(&Js::of(&oauth)).unwrap();
        assert_eq!(problems.len(), 6);
        assert_eq!(
            problems[2],
            "The URL the code is exchanged at has to be http or https — \"ftp://x\" is ftp."
        );
        let none = json!({ "label": "N", "kind": "none", "secretNames": ["A", "B"] });
        assert!(connector_setup_problems(&Js::of(&none)).unwrap()[0].contains("need A, B —"));
        let token = json!({ "label": "N", "kind": "token", "secretNames": [] });
        assert_eq!(connector_setup_problems(&Js::of(&token)).unwrap().len(), 1);
    }
}
