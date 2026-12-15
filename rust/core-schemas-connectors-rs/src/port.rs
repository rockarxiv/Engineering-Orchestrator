//! The Rust port of `packages/core/src/schemas/connectors.ts`: a connector is an MCP server
//! with a setup flow (EO-315).
//!
//! The schemas stay in TypeScript; these are the functions the file exports, with
//! `httpUrlFault` (`schemas/httpUrl.ts`) ported beside them. A faithful translation: values
//! are read with JS semantics (`eo_js`), so a setup the types never promised throws or
//! answers where the original does.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::Value;

/// `String.prototype.trim`, on code units. (Copied from `rust/core-watch-rs`.)
fn trim_units(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// `expr.trim()`: throws as JS does on anything that is not a string.
fn trimmed(value: &Js<'_>, expr: &str) -> Result<String, String> {
    match value.kind() {
        Kind::String(u) => Ok(String::from_utf16_lossy(trim_units(&u))),
        Kind::Undefined => {
            Err("TypeError: Cannot read properties of undefined (reading 'trim')".into())
        }
        Kind::Null => Err("TypeError: Cannot read properties of null (reading 'trim')".into()),
        _ => Err(format!("TypeError: {expr}.trim is not a function")),
    }
}

fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// `list.includes(value)`: an array's SameValueZero, or a string's substring search.
fn includes(list: &Js<'_>, value: &Js<'_>, expr: &str) -> Result<bool, String> {
    if let Kind::String(haystack) = list.kind() {
        let needle: Vec<u16> = value.to_js_string().encode_utf16().collect();
        return Ok(needle.is_empty() || haystack.windows(needle.len()).any(|w| w == needle));
    }
    let items = list.array_for("includes", expr)?;
    Ok(items
        .iter()
        .any(|item| same_value_zero(&Js::of(item), value)))
}

/// `list.join(", ")`: nullish elements as empty.
fn join(items: &[&Value]) -> String {
    items
        .iter()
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

/// `secretNames.filter((name) => !secretsSet.includes(name))`.
fn missing<'v>(setup: &'v Js<'_>, secrets_set: &Js<'_>) -> Result<Vec<&'v Value>, String> {
    setup.filter("setup.secretNames", |name| {
        Ok(!includes(secrets_set, name, "secretsSet")?)
    })
}

/// Port of `connectorConnected` (`packages/core/src/schemas/connectors.ts:175`).
pub fn connector_connected(setup: Value, secrets_set: Value) -> Result<bool, String> {
    let (setup, secrets_set) = (Js::of(&setup), Js::of(&secrets_set));
    setup
        .get("secretNames")?
        .every("setup.secretNames", |name| {
            includes(&secrets_set, name, "secretsSet")
        })
}

/// Port of `connectorProblem` (`packages/core/src/schemas/connectors.ts:188`).
pub fn connector_problem(setup: Value, secrets_set: Value) -> Result<Value, String> {
    let (setup, secrets_set) = (Js::of(&setup), Js::of(&secrets_set));
    let names = setup.get("secretNames")?;
    let missing = missing(&names, &secrets_set)?;
    if missing.is_empty() {
        return Ok(Value::Null);
    }
    let label = setup.get("label")?.to_js_string();
    let how = if setup.get("kind")?.is_str("oauth") {
        "signing in stores"
    } else {
        "EO still needs"
    };
    Ok(Value::String(format!(
        "{label} is not connected yet — {how} {}.",
        join(&missing)
    )))
}

/// `/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)`.
fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What `httpUrlFault` (`packages/core/src/schemas/httpUrl.ts:38`) finds.
enum Fault {
    Empty,
    NoScheme,
    NotHttp(String),
    NoHost,
}

/// Port of `httpUrlFault`.
fn http_url_fault(url: &str) -> Option<Fault> {
    if url.is_empty() {
        return Some(Fault::Empty);
    }
    // `/^([A-Za-z][A-Za-z0-9+.-]*):\/\//`
    let scheme_len = url
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || b"+.-".contains(b))
        .count();
    let starts_alpha = url.bytes().next().is_some_and(|b| b.is_ascii_alphabetic());
    if !starts_alpha || !url[scheme_len..].starts_with("://") {
        return Some(Fault::NoScheme);
    }
    let protocol = url[..scheme_len].to_ascii_lowercase();
    if protocol != "http" && protocol != "https" {
        return Some(Fault::NotHttp(protocol));
    }
    let rest = &url[scheme_len + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Some(Fault::NoHost);
    }
    None
}

/// `oauthUrlProblems`.
fn oauth_url_problems(url: &Js<'_>, role: &str) -> Result<Option<String>, String> {
    let trimmed = trimmed(url, "url")?;
    let capitalised = capitalise(role);
    Ok(http_url_fault(&trimmed).map(|fault| match fault {
        Fault::Empty => format!("An OAuth connector needs {role}."),
        Fault::NoScheme => format!(
            "{capitalised} is not a URL — \"{trimmed}\" has to start with http:// or https://."
        ),
        Fault::NotHttp(protocol) => {
            format!("{capitalised} has to be http or https — \"{trimmed}\" is {protocol}.")
        }
        Fault::NoHost => format!("{capitalised} has no host in it — \"{trimmed}\"."),
    }))
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Port of `connectorSetupProblems` (`packages/core/src/schemas/connectors.ts:206`).
pub fn connector_setup_problems(setup: Value) -> Result<Vec<String>, String> {
    let setup = Js::of(&setup);
    let mut problems = Vec::new();

    if trimmed(&setup.get("label")?, "setup.label")?.is_empty() {
        problems.push("A connector needs a name to put on its Connect button.".to_owned());
    }

    let mut seen: Vec<Js<'_>> = Vec::new();
    let names = setup.get("secretNames")?;
    let listed = iterate(&names, "setup.secretNames")?;
    for name in &listed {
        let text = name.to_js_string();
        if !is_env_name(&text) {
            problems.push(format!(
                "\"{text}\" is not an environment-variable name: use letters, digits and underscores, not starting with a digit."
            ));
            continue;
        }
        if seen.iter().any(|s| same_value_zero(s, name)) {
            problems.push(format!(
                "\"{text}\" is listed twice — one name holds one value."
            ));
        }
        seen.push(name.clone());
    }

    let kind = setup.get("kind")?;
    let label = || Ok::<_, String>(setup.get("label")?.to_js_string());
    if kind.is_str("oauth") {
        let oauth = setup.get("oauth")?;
        if oauth.is_null() {
            problems.push(format!(
                "\"{}\" signs in with OAuth but says nothing about where — it needs an authorize URL, a token URL and a client id.",
                label()?
            ));
        } else {
            let urls = [
                ("authorizeUrl", "the URL the person is sent to"),
                ("tokenUrl", "the URL the code is exchanged at"),
            ];
            for (field, role) in urls {
                problems.extend(oauth_url_problems(&oauth.get(field)?, role)?);
            }
            if trimmed(&oauth.get("clientId")?, "oauth.clientId")?.is_empty() {
                problems.push("An OAuth connector needs a client id.".to_owned());
            }
            let token = oauth.get("tokenSecretName")?;
            if !includes(&setup.get("secretNames")?, &token, "setup.secretNames")? {
                problems.push(format!(
                    "\"{}\" is where the token would be stored, but it is not one of the secrets \"{}\" declares.",
                    oauth.get("tokenSecretName")?.to_js_string(),
                    label()?
                ));
            }
            let names = setup.get("secretNames")?;
            let extra = names.filter("setup.secretNames", |name| {
                Ok(!name.strict_eq(&oauth.get("tokenSecretName")?))
            })?;
            if !extra.is_empty() {
                problems.push(format!(
                    "\"{}\" signs in with OAuth, which stores one value — so it cannot also ask for {}. A connector that needs a value somebody types is a `token` connector.",
                    label()?,
                    join(&extra)
                ));
            }
        }
    } else if kind.is_str("token")
        && setup
            .get("secretNames")?
            .get("length")?
            .strict_eq(&Js::owned(Value::from(0)))
    {
        problems.push(format!(
            "\"{}\" is connected by pasting a value, but declares no secret to paste it into.",
            label()?
        ));
    } else if kind.is_str("none") && setup.get("secretNames")?.get("length")?.to_number() > 0.0 {
        let names = setup.get("secretNames")?;
        let all: Vec<&Value> = names
            .array_for("join", "setup.secretNames")?
            .iter()
            .collect();
        problems.push(format!(
            "\"{}\" has nothing to connect, so it cannot need {} — there would be no button to set them with. Say `token` or `oauth` if it needs a value.",
            label()?,
            join(&all)
        ));
    }

    Ok(problems)
}

/// `for (const each of value)`: arrays by element, strings by code point.
/// (Copied from `rust/archive-rs`.)
fn iterate<'v>(value: &'v Js<'_>, name: &str) -> Result<Vec<Js<'v>>, String> {
    match value.kind() {
        Kind::Array(items) => Ok(items.iter().map(Js::of).collect()),
        Kind::String(units) => Ok(char::decode_utf16(units)
            .map(|c| Js::owned(Value::String(c.map_or('\u{FFFD}', |c| c).to_string())))
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn oauth(authorize: &str) -> Value {
        json!({
            "label": "Slack", "kind": "oauth", "secretNames": ["T"],
            "oauth": { "authorizeUrl": authorize, "tokenUrl": "https://s/t", "clientId": "c", "tokenSecretName": "T" },
        })
    }

    #[test]
    fn connected_and_problems() {
        let setup = json!({ "label": "Slack", "kind": "token", "secretNames": ["A", "B"] });
        assert!(!connector_connected(setup.clone(), json!(["A"])).unwrap());
        assert_eq!(
            connector_problem(setup.clone(), json!(["A"])).unwrap(),
            json!("Slack is not connected yet — EO still needs B.")
        );
        assert_eq!(
            connector_problem(setup, json!(["A", "B"])).unwrap(),
            Value::Null
        );
        assert!(connector_connected(json!({}), json!([])).is_err());
    }

    #[test]
    fn setup_problems_name_each_fault() {
        assert!(
            connector_setup_problems(oauth("https://s/a"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            connector_setup_problems(oauth(" ftp://x ")).unwrap(),
            vec!["The URL the person is sent to has to be http or https — \"ftp://x\" is ftp."]
        );
        assert_eq!(
            connector_setup_problems(oauth("http://?q")).unwrap(),
            vec!["The URL the person is sent to has no host in it — \"http://?q\"."]
        );
        assert!(
            connector_setup_problems(oauth("x"))
                .unwrap()
                .iter()
                .any(|p| p.contains("is not a URL"))
        );
        let twice = json!({ "label": "S", "kind": "token", "secretNames": ["A", "A", "1"] });
        assert_eq!(connector_setup_problems(twice).unwrap().len(), 2);
        assert!(connector_setup_problems(Value::Null).is_err());
    }
}
