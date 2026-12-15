//! The Rust port of the pure half of `apps/desktop/src/main/packs/developer/jira/`: the auth
//! header and base URL (`client.ts`), the ADF conversion and field shape (`cloud.ts`), and
//! how an item's text reads in Jira (`description.ts`). The clients, which take `fetch`, stay
//! in TypeScript.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`).

#![forbid(unsafe_code)]

use base64::Engine;
use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Value, json};

const HEADING: &str = "Acceptance criteria:";

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// The template literal `${value}`.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `a ?? b` on two reads.
fn either<'v>(a: Js<'v>, b: Js<'v>) -> Js<'v> {
    if a.is_nullish() { b } else { a }
}

/// Port of `authHeader` (`apps/desktop/src/main/packs/developer/jira/client.ts:186`).
///
/// `Buffer.from(string)` encodes UTF-8, and base64 is the standard alphabet with padding.
pub fn auth_header(connection: Value) -> Result<String, String> {
    let connection = Js::of(&connection);
    if connection.get("flavour")?.is_str("cloud") {
        let email = either(connection.get("email")?, Js::owned(json!("")));
        let pair = format!("{}:{}", tpl(&email), tpl(&connection.get("token")?));
        let encoded = base64::engine::general_purpose::STANDARD.encode(pair.as_bytes());
        return Ok(format!("Basic {encoded}"));
    }
    Ok(format!("Bearer {}", tpl(&connection.get("token")?)))
}

/// Port of `normaliseBaseUrl` (`apps/desktop/src/main/packs/developer/jira/client.ts:195`).
pub fn normalise_base_url(base_url: String) -> Result<String, String> {
    Ok(trim(&base_url).trim_end_matches('/').to_owned())
}

/// Port of `toAdf` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:28`).
pub fn to_adf(text: String) -> Result<Value, String> {
    let mut paragraphs = Vec::new();
    let mut rest = text.as_str();
    // `text.split(/\n{2,}/)`
    while let Some(at) = rest.find("\n\n") {
        paragraphs.push(&rest[..at]);
        rest = rest[at..].trim_start_matches('\n');
    }
    paragraphs.push(rest);
    let blocks: Vec<Value> = paragraphs
        .into_iter()
        .map(trim)
        .filter(|block| !block.is_empty())
        .map(|block| json!({ "type": "paragraph", "content": [{ "type": "text", "text": block }] }))
        .collect();
    let content = if blocks.is_empty() {
        vec![json!({ "type": "paragraph", "content": [] })]
    } else {
        blocks
    };
    Ok(json!({ "type": "doc", "version": 1, "content": content }))
}

/// Port of `fromAdf` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:51`).
pub fn from_adf(value: Value) -> Result<String, String> {
    from_adf_node(&Js::of(&value))
}

fn from_adf_node(node: &Js<'_>) -> Result<String, String> {
    match node.kind() {
        Kind::String(_) => return Ok(node.as_string().unwrap_or_default()),
        Kind::Array(_) | Kind::Object(_) => {}
        _ => return Ok(String::new()),
    }
    if let Some(text) = node.get("text")?.as_string() {
        return Ok(text);
    }
    let joined = match node.get("content")?.kind() {
        Kind::Array(children) => children
            .iter()
            .map(|child| from_adf_node(&Js::of(child)))
            .collect::<Result<String, String>>()?,
        _ => String::new(),
    };
    let kind = node.get("type")?;
    Ok(if kind.is_str("paragraph") {
        format!("{joined}\n\n")
    } else if kind.is_str("listItem") {
        format!("- {}\n", trim(&joined))
    } else if kind.is_str("bulletList") || kind.is_str("orderedList") {
        format!("{joined}\n")
    } else {
        joined
    })
}

/// Port of `toField` (`apps/desktop/src/main/packs/developer/jira/cloud.ts:298`).
pub fn to_field(raw: Value) -> Result<Value, String> {
    let raw = Js::of(&raw);
    let empty = || Js::owned(json!(""));
    let id = either(either(raw.get("fieldId")?, raw.get("key")?), empty());
    let name = either(
        either(
            either(raw.get("name")?, raw.get("fieldId")?),
            raw.get("key")?,
        ),
        empty(),
    );
    let required = either(raw.get("required")?, Js::owned(json!(false)));
    let schema = raw.get("schema")?;
    let schema_type = if schema.is_nullish() {
        Js::UNDEFINED
    } else {
        schema.get("type")?
    };
    let schema_type = either(schema_type, Js::owned(json!("string")));
    let allowed = either(raw.get("allowedValues")?, Js::owned(json!([])));
    let allowed_values = allowed
        .array_for("map", "(raw.allowedValues ?? [])")?
        .iter()
        .map(|entry| {
            let entry = Js::of(entry);
            Ok(json!({
                "id": either(entry.get("id")?, empty()).to_value(),
                "value": either(either(either(entry.get("value")?, entry.get("name")?), entry.get("id")?), empty())
                    .to_value(),
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({
        "id": id.to_value(),
        "name": name.to_value(),
        "required": required.to_value(),
        "schemaType": schema_type.to_value(),
        "allowedValues": allowed_values,
    }))
}

/// `normalise`: `text.replace(/\r\n?/g, "\n")`.
fn normalise(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// `acceptanceCriteriaOf(item)` from `@eo/core`, with no shape: the conventional field.
fn acceptance_criteria_of(item: &Js<'_>) -> Result<Vec<String>, String> {
    let spec = item.get("spec")?;
    let raw = if spec.is_nullish() {
        Js::UNDEFINED
    } else {
        spec.get("acceptance_criteria")?
    };
    let Kind::Array(raw) = raw.kind() else {
        return Ok(Vec::new());
    };
    Ok(raw
        .iter()
        .filter_map(|entry| Js::of(entry).as_string())
        .filter(|entry| !trim(entry).is_empty())
        .collect())
}

/// Port of `toJiraDescription` (`apps/desktop/src/main/packs/developer/jira/description.ts:23`).
pub fn to_jira_description(item: Value) -> Result<String, String> {
    let item = Js::of(&item);
    let body = either(item.get("body")?, Js::owned(json!("")));
    let Some(body) = body.as_string() else {
        return Err("TypeError: text.replace is not a function".to_owned());
    };
    let body = normalise(&body);
    let criteria = acceptance_criteria_of(&item)?;
    let listed = if criteria.is_empty() {
        String::new()
    } else {
        let lines: Vec<String> = criteria.iter().map(|line| format!("- {line}")).collect();
        format!("\n\n{HEADING}\n{}", lines.join("\n"))
    };
    Ok(trim(&format!("{}{listed}", trim(&body))).to_owned())
}

/// Port of `splitJiraDescription` (`apps/desktop/src/main/packs/developer/jira/description.ts:46`).
pub fn split_jira_description(description: String) -> Result<Value, String> {
    let text = normalise(&description);
    let whole = json!({ "body": trim(&text), "criteria": [] });
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(heading) = lines.iter().rposition(|line| trim(line) == HEADING) else {
        return Ok(whole);
    };
    let mut criteria = Vec::new();
    for line in &lines[heading + 1..] {
        let trimmed = trim(line);
        if trimmed.is_empty() {
            continue;
        }
        let Some(item) = trimmed.strip_prefix("- ") else {
            return Ok(whole);
        };
        criteria.push(trim(item).to_owned());
    }
    if criteria.is_empty() {
        return Ok(whole);
    }
    Ok(json!({ "body": trim(&lines[..heading].join("\n")), "criteria": criteria }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_header_matches_buffer_base64() {
        let cloud = json!({ "flavour": "cloud", "email": "a@b.c", "token": "tök" });
        assert_eq!(auth_header(cloud).unwrap(), "Basic YUBiLmM6dMO2aw==");
        let dc = json!({ "flavour": "datacenter", "token": "pat" });
        assert_eq!(auth_header(dc).unwrap(), "Bearer pat");
        let no_email = json!({ "flavour": "cloud", "token": "t" });
        assert_eq!(auth_header(no_email).unwrap(), "Basic OnQ=");
    }

    #[test]
    fn adf_round_trip() {
        let doc = to_adf("one\n\n\n two \n\n".into()).unwrap();
        assert_eq!(doc["content"].as_array().unwrap().len(), 2);
        assert_eq!(from_adf(doc).unwrap(), "one\n\ntwo\n\n");
        let empty = to_adf("  ".into()).unwrap();
        assert_eq!(
            empty["content"],
            json!([{ "type": "paragraph", "content": [] }])
        );
        let list = json!({ "type": "bulletList", "content": [{ "type": "listItem", "content": [{ "text": " a " }] }] });
        assert_eq!(from_adf(list).unwrap(), "- a\n\n");
        assert_eq!(from_adf(json!(3)).unwrap(), "");
    }

    #[test]
    fn descriptions_split_back() {
        let item = json!({ "body": "Body\r\n", "spec": { "acceptance_criteria": ["x", " ", 3] } });
        let text = to_jira_description(item).unwrap();
        assert_eq!(text, "Body\n\nAcceptance criteria:\n- x");
        let split = split_jira_description(text).unwrap();
        assert_eq!(split, json!({ "body": "Body", "criteria": ["x"] }));
        let prose = split_jira_description("Acceptance criteria:\nsome prose".into()).unwrap();
        assert_eq!(prose["criteria"], json!([]));
    }

    #[test]
    fn fields_default() {
        let field = to_field(json!({ "key": "k", "allowedValues": [{ "name": "n" }] })).unwrap();
        assert_eq!(
            field,
            json!({ "id": "k", "name": "k", "required": false, "schemaType": "string",
                    "allowedValues": [{ "id": "", "value": "n" }] })
        );
        assert!(to_field(json!({ "allowedValues": [null] })).is_err());
    }
}
