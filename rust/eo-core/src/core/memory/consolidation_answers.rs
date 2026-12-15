//! The answers a memory consolidation's side calls are held to (`memory/consolidation.ts` and
//! `consolidationBatches.ts` over `@eo/core`'s schemas, EO-573/EO-574/EO-575/EO-596/EO-913): a
//! batch's operations (`consolidationAnswerSchema`), a container's end (`containerDoneAnswerSchema`),
//! the cross-batch pass's candidates (`mergeCandidatesSchema`) and the skill proposals
//! (`skillProposalsAnswerSchema`) — each as the JSON Schema a backend is handed and as zod 4 parses
//! an answer against it, the call's own checks (`superRefine`) included.
//!
//! zod 4's order is kept: fields in the shape's order, unknown keys left out, strings trimmed
//! before they are measured; a value of the wrong type is an issue that stops every refinement
//! above it, as is an array longer than its maximum (reported alone, its elements unread) and a
//! discriminator no option has, while a length or pattern check that fails lets them run. A
//! length check still measures a value of the wrong type that has a length (a string where an
//! array was asked, an array where a string was).
//!
//! Held to the TypeScript by `apps/shell/tests/ported/memory_consolidation.rs`, replaying
//! `ported-memory-consolidation.json`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::answers::{AnswerSchema, Issue};
use super::consolidation_prompts::{REWRITE_REASONS, SKILL_PROPOSAL_SECTIONS};

// recorded-literal: MAX_MEMORY_RETIRE_REASON_CHARS from @eo/core
const MAX_RETIRE_REASON: usize = 300;
// recorded-literal: MAX_MEMORY_NOTE_CHARS from @eo/core
const MAX_BODY: usize = 1_000;
// recorded-literal: MAX_SKILL_PROPOSALS from @eo/core
const MAX_PROPOSALS: usize = 3;
// recorded-literal: SKILL_SLUG_MAX_LENGTH from @eo/core
const SLUG_MAX: usize = 64;
// recorded-literal: MAX_SKILL_PROPOSAL_DESCRIPTION_CHARS from @eo/core
const DESCRIPTION_MAX: usize = 300;
// recorded-literal: MAX_SKILL_PROPOSAL_BODY_CHARS from @eo/core
const SKILL_BODY_MAX: usize = 12_000;
/// `MemoryScopeKindSchema`'s options.
const SCOPE_KINDS: [&str; 3] = ["project", "workspace", "container"];
const SLUG_PATTERN: &str = "^[a-z0-9]+(?:-[a-z0-9]+)*$";

/// What one parse has found: each issue, and whether it stops what is above it.
#[derive(Default)]
struct Found {
    issues: Vec<(Issue, bool)>,
}

impl Found {
    fn add(&mut self, path: &[String], message: String, aborts: bool) {
        self.issues.push((
            Issue {
                path: path.to_vec(),
                message,
            },
            aborts,
        ));
    }

    /// Whether an issue since `from` stops a refinement (zod's `aborted(payload, from)`).
    fn aborted(&self, from: usize) -> bool {
        self.issues[from..].iter().any(|(_, aborts)| *aborts)
    }

    fn finish(self, value: Value) -> Result<Value, Vec<Issue>> {
        if self.issues.is_empty() {
            Ok(value)
        } else {
            Err(self.issues.into_iter().map(|(issue, _)| issue).collect())
        }
    }
}

fn at(path: &[String], key: impl ToString) -> Vec<String> {
    let mut path = path.to_vec();
    path.push(key.to_string());
    path
}

fn received(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn wrong_type(found: &mut Found, path: &[String], what: &str, value: Option<&Value>) {
    found.add(
        path,
        format!(
            "Invalid input: expected {what}, received {}",
            received(value)
        ),
        true,
    );
}

/// A length check on what was given, whatever its type: zod's `when` runs it on anything with a
/// length — a string's UTF-16 units, an array's elements.
fn measure(
    found: &mut Found,
    path: &[String],
    value: Option<&Value>,
    min: Option<usize>,
    max: Option<usize>,
) {
    let (length, origin, unit) = match value {
        Some(Value::String(text)) => (super::js::length(text), "string", "characters"),
        Some(Value::Array(elements)) => (elements.len(), "array", "items"),
        _ => return,
    };
    if let Some(min) = min
        && length < min
    {
        found.add(
            path,
            format!("Too small: expected {origin} to have >={min} {unit}"),
            false,
        );
    }
    if let Some(max) = max
        && length > max
    {
        found.add(
            path,
            format!("Too big: expected {origin} to have <={max} {unit}"),
            false,
        );
    }
}

/// A pattern or a refinement on a string: a message, or none where it holds.
type Check = dyn Fn(&str) -> Option<String>;

/// A string field's checks after its type: lengths, then patterns and refinements.
struct Text<'a> {
    trim: bool,
    min: Option<usize>,
    max: Option<usize>,
    then: &'a [&'a Check],
}

const PLAIN: Text<'static> = Text {
    trim: false,
    min: None,
    max: None,
    then: &[],
};

/// `z.string()` with its checks.
fn string(found: &mut Found, path: &[String], value: Option<&Value>, checks: &Text<'_>) -> Value {
    let Some(Value::String(given)) = value else {
        wrong_type(found, path, "string", value);
        measure(found, path, value, checks.min, checks.max);
        return Value::Null;
    };
    let kept = if checks.trim {
        crate::ported::js_trim(given).to_owned()
    } else {
        given.clone()
    };
    measure(
        found,
        path,
        Some(&Value::String(kept.clone())),
        checks.min,
        checks.max,
    );
    for check in checks.then {
        if let Some(message) = check(&kept) {
            found.add(path, message, false);
        }
    }
    Value::String(kept)
}

/// `z.array(item)` with `.min()` or `.max()`.
fn array(
    found: &mut Found,
    path: &[String],
    value: Option<&Value>,
    min: Option<usize>,
    max: Option<usize>,
    item: &dyn Fn(&mut Found, &[String], &Value) -> Value,
) -> Value {
    let Some(Value::Array(elements)) = value else {
        wrong_type(found, path, "array", value);
        measure(found, path, value, min, max);
        return Value::Null;
    };
    if let Some(max) = max
        && elements.len() > max
    {
        found.add(
            path,
            format!("Too big: expected array to have <={max} items"),
            true,
        );
        return Value::Null;
    }
    let parsed = elements
        .iter()
        .enumerate()
        .map(|(index, element)| item(found, &at(path, index), element))
        .collect();
    measure(found, path, value, min, None);
    Value::Array(parsed)
}

fn object<'v>(
    found: &mut Found,
    path: &[String],
    value: Option<&'v Value>,
) -> Option<&'v Map<String, Value>> {
    match value {
        Some(Value::Object(fields)) => Some(fields),
        other => {
            wrong_type(found, path, "object", other);
            None
        }
    }
}

fn boolean(found: &mut Found, path: &[String], value: Option<&Value>) -> Value {
    match value {
        Some(Value::Bool(flag)) => Value::Bool(*flag),
        other => {
            wrong_type(found, path, "boolean", other);
            Value::Null
        }
    }
}

/// `z.enum(options)`.
fn one_of(found: &mut Found, path: &[String], value: Option<&Value>, options: &[&str]) -> Value {
    match value.and_then(Value::as_str) {
        Some(given) if options.contains(&given) => Value::String(given.to_owned()),
        _ => {
            let said = options
                .iter()
                .map(|option| format!("\"{option}\""))
                .collect::<Vec<_>>()
                .join("|");
            found.add(
                path,
                format!("Invalid option: expected one of {said}"),
                true,
            );
            Value::Null
        }
    }
}

fn ids(found: &mut Found, path: &[String], value: Option<&Value>, min: Option<usize>) -> Value {
    array(found, path, value, min, None, &|found, path, id| {
        string(found, path, Some(id), &PLAIN)
    })
}

fn trimmed(min: usize, max: usize) -> Text<'static> {
    Text {
        trim: true,
        min: Some(min),
        max: Some(max),
        then: &[],
    }
}

fn texts(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Whose ids an answer may name, and where each was first named (`checkOperations`).
struct Naming<'a> {
    known: &'a HashSet<String>,
    named: HashMap<String, String>,
}

impl Naming<'_> {
    fn name(&mut self, found: &mut Found, id: &str, path: Vec<String>) {
        if !self.known.contains(id) {
            found.add(
                &path,
                format!("names an entry it was not given: {id}"),
                false,
            );
        } else if let Some(first) = self.named.get(id) {
            found.add(
                &path,
                format!("names {id} again, already named at {first}"),
                false,
            );
        } else {
            self.named.insert(id.to_owned(), path.join("."));
        }
    }
}

fn known_of(sent: &[Value]) -> HashSet<String> {
    sent.iter()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect()
}

fn schema(
    json: Value,
    parse: impl Fn(&Value) -> Result<Value, Vec<Issue>> + 'static,
) -> AnswerSchema {
    AnswerSchema {
        json,
        parse: Rc::new(parse),
    }
}

fn body_json(max: usize) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": max })
}

fn ids_json(min: Option<usize>) -> Value {
    let mut list = Map::new();
    if let Some(min) = min {
        list.insert("minItems".into(), json!(min));
    }
    list.insert("type".into(), json!("array"));
    list.insert("items".into(), json!({ "type": "string" }));
    Value::Object(list)
}

fn closed(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

fn top(properties: Value, required: &[&str]) -> Value {
    let mut schema = Map::new();
    schema.insert(
        "$schema".into(),
        json!("https://json-schema.org/draft/2020-12/schema"),
    );
    if let Value::Object(rest) = closed(properties, required) {
        schema.extend(rest);
    }
    Value::Object(schema)
}

// ── consolidationAnswerSchema ──

/// `consolidationAnswerSchema(sent)`: retire, merge and rewrite, each naming only entries it was
/// given and none twice, every rewrite with its reason.
pub fn consolidation(sent: &[Value]) -> AnswerSchema {
    let known = known_of(sent);
    let reasons: Vec<&str> = REWRITE_REASONS.to_vec();
    let json = top(
        json!({
            "retire": { "type": "array", "items": closed(json!({ "id": { "type": "string" }, "reason": body_json(MAX_RETIRE_REASON) }), &["id", "reason"]) },
            "merge": { "type": "array", "items": closed(json!({ "from": ids_json(Some(2)), "body": body_json(MAX_BODY), "contradictsRepositoryFile": { "type": "boolean" } }), &["from", "body", "contradictsRepositoryFile"]) },
            "rewrite": { "type": "array", "items": closed(json!({ "id": { "type": "string" }, "body": body_json(MAX_BODY), "contradictsRepositoryFile": { "type": "boolean" }, "reason": { "type": "string", "enum": reasons } }), &["id", "body", "contradictsRepositoryFile", "reason"]) },
        }),
        &["retire", "merge", "rewrite"],
    );
    schema(json, move |answer| {
        let mut found = Found::default();
        let Some(fields) = object(&mut found, &[], Some(answer)) else {
            return found.finish(Value::Null);
        };
        let root: Vec<String> = Vec::new();
        let retire = array(
            &mut found,
            &at(&root, "retire"),
            fields.get("retire"),
            None,
            None,
            &|found, path, item| {
                let Some(fields) = object(found, path, Some(item)) else {
                    return Value::Null;
                };
                let id = string(found, &at(path, "id"), fields.get("id"), &PLAIN);
                let reason = string(
                    found,
                    &at(path, "reason"),
                    fields.get("reason"),
                    &trimmed(1, MAX_RETIRE_REASON),
                );
                json!({ "id": id, "reason": reason })
            },
        );
        let merge = array(
            &mut found,
            &at(&root, "merge"),
            fields.get("merge"),
            None,
            None,
            &|found, path, item| {
                let Some(fields) = object(found, path, Some(item)) else {
                    return Value::Null;
                };
                let from = ids(found, &at(path, "from"), fields.get("from"), Some(2));
                let body = string(
                    found,
                    &at(path, "body"),
                    fields.get("body"),
                    &trimmed(1, MAX_BODY),
                );
                let flag = boolean(
                    found,
                    &at(path, "contradictsRepositoryFile"),
                    fields.get("contradictsRepositoryFile"),
                );
                json!({ "from": from, "body": body, "contradictsRepositoryFile": flag })
            },
        );
        let rewrite = array(
            &mut found,
            &at(&root, "rewrite"),
            fields.get("rewrite"),
            None,
            None,
            &|found, path, item| {
                let Some(fields) = object(found, path, Some(item)) else {
                    return Value::Null;
                };
                let id = string(found, &at(path, "id"), fields.get("id"), &PLAIN);
                let body = string(
                    found,
                    &at(path, "body"),
                    fields.get("body"),
                    &trimmed(1, MAX_BODY),
                );
                let flag = boolean(
                    found,
                    &at(path, "contradictsRepositoryFile"),
                    fields.get("contradictsRepositoryFile"),
                );
                let reason = one_of(
                    found,
                    &at(path, "reason"),
                    fields.get("reason"),
                    &REWRITE_REASONS,
                );
                json!({ "id": id, "body": body, "contradictsRepositoryFile": flag, "reason": reason })
            },
        );
        let parsed = json!({ "retire": retire, "merge": merge, "rewrite": rewrite });
        if !found.aborted(0) {
            let mut naming = Naming {
                known: &known,
                named: HashMap::new(),
            };
            for (index, retire) in parsed["retire"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                naming.name(
                    &mut found,
                    retire["id"].as_str().unwrap_or_default(),
                    vec!["retire".into(), index.to_string(), "id".into()],
                );
            }
            for (index, merge) in parsed["merge"].as_array().into_iter().flatten().enumerate() {
                for (place, id) in texts(&merge["from"]).into_iter().enumerate() {
                    naming.name(
                        &mut found,
                        id,
                        vec![
                            "merge".into(),
                            index.to_string(),
                            "from".into(),
                            place.to_string(),
                        ],
                    );
                }
            }
            for (index, rewrite) in parsed["rewrite"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                naming.name(
                    &mut found,
                    rewrite["id"].as_str().unwrap_or_default(),
                    vec!["rewrite".into(), index.to_string(), "id".into()],
                );
            }
        }
        found.finish(parsed)
    })
}

// ── containerDoneAnswerSchema ──

/// `containerDoneAnswerSchema(sent)`: the facts kept, each drawn from entries it was given, none
/// drawn on twice.
pub fn container_done(sent: &[Value]) -> AnswerSchema {
    let known = known_of(sent);
    let json = top(
        json!({
            "keep": { "type": "array", "items": closed(json!({ "from": ids_json(Some(1)), "body": body_json(MAX_BODY) }), &["from", "body"]) },
        }),
        &["keep"],
    );
    schema(json, move |answer| {
        let mut found = Found::default();
        let Some(fields) = object(&mut found, &[], Some(answer)) else {
            return found.finish(Value::Null);
        };
        let keep = array(
            &mut found,
            &["keep".to_owned()],
            fields.get("keep"),
            None,
            None,
            &|found, path, item| {
                let Some(fields) = object(found, path, Some(item)) else {
                    return Value::Null;
                };
                let from = ids(found, &at(path, "from"), fields.get("from"), Some(1));
                let body = string(
                    found,
                    &at(path, "body"),
                    fields.get("body"),
                    &trimmed(1, MAX_BODY),
                );
                json!({ "from": from, "body": body })
            },
        );
        let parsed = json!({ "keep": keep });
        if !found.aborted(0) {
            let mut naming = Naming {
                known: &known,
                named: HashMap::new(),
            };
            for (index, keep) in parsed["keep"].as_array().into_iter().flatten().enumerate() {
                for (place, id) in texts(&keep["from"]).into_iter().enumerate() {
                    naming.name(
                        &mut found,
                        id,
                        vec![
                            "keep".into(),
                            index.to_string(),
                            "from".into(),
                            place.to_string(),
                        ],
                    );
                }
            }
        }
        found.finish(parsed)
    })
}

// ── mergeCandidatesSchema ──

/// `mergeCandidatesSchema(entries)`: groups of at least two ids, each one it was given and in at
/// most one group.
pub fn merge_candidates(entries: &[Value]) -> AnswerSchema {
    let known = known_of(entries);
    let json = top(
        json!({ "groups": { "type": "array", "items": closed(json!({ "ids": ids_json(Some(2)) }), &["ids"]) } }),
        &["groups"],
    );
    schema(json, move |answer| {
        let mut found = Found::default();
        let Some(fields) = object(&mut found, &[], Some(answer)) else {
            return found.finish(Value::Null);
        };
        let groups = array(
            &mut found,
            &["groups".to_owned()],
            fields.get("groups"),
            None,
            None,
            &|found, path, item| {
                let Some(fields) = object(found, path, Some(item)) else {
                    return Value::Null;
                };
                json!({ "ids": ids(found, &at(path, "ids"), fields.get("ids"), Some(2)) })
            },
        );
        let parsed = json!({ "groups": groups });
        if !found.aborted(0) {
            let mut named = HashSet::new();
            for (index, group) in parsed["groups"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                for (place, id) in texts(&group["ids"]).into_iter().enumerate() {
                    let path = vec![
                        "groups".into(),
                        index.to_string(),
                        "ids".into(),
                        place.to_string(),
                    ];
                    if !known.contains(id) {
                        found.add(
                            &path,
                            format!("names an entry it was not given: {id}"),
                            false,
                        );
                    } else if named.contains(id) {
                        found.add(&path, format!("names {id} in two groups"), false);
                    }
                    named.insert(id.to_owned());
                }
            }
        }
        found.finish(parsed)
    })
}

// ── skillProposalsAnswerSchema ──

fn slug_shaped(slug: &str) -> bool {
    !slug.is_empty()
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn proposal_json(improvement: bool) -> Value {
    let mut properties = Map::new();
    properties.insert(
        "kind".into(),
        json!({ "type": "string", "const": if improvement { "improvement" } else { "new" } }),
    );
    if improvement {
        properties.insert("target".into(), json!({ "type": "string", "minLength": 1 }));
    }
    properties.insert(
        "slug".into(),
        json!({ "type": "string", "maxLength": SLUG_MAX, "pattern": SLUG_PATTERN }),
    );
    properties.insert("name".into(), body_json(80));
    properties.insert("description".into(), body_json(DESCRIPTION_MAX));
    properties.insert(
        "scope".into(),
        closed(
            json!({ "kind": { "type": "string", "enum": SCOPE_KINDS }, "id": { "type": "string", "minLength": 1 } }),
            &["kind", "id"],
        ),
    );
    properties.insert(
        "evidence".into(),
        closed(
            json!({ "entryIds": ids_json(Some(1)), "itemIds": ids_json(None) }),
            &["entryIds", "itemIds"],
        ),
    );
    properties.insert("body".into(), body_json(SKILL_BODY_MAX));
    let mut required = vec!["kind"];
    if improvement {
        required.push("target");
    }
    required.extend(["slug", "name", "description", "scope", "evidence", "body"]);
    closed(Value::Object(properties), &required)
}

/// One proposal (`SkillProposalSchema`, a union on `kind`).
fn proposal(found: &mut Found, path: &[String], value: &Value) -> Value {
    let Some(fields) = object(found, path, Some(value)) else {
        return Value::Null;
    };
    let improvement = match fields.get("kind").and_then(Value::as_str) {
        Some("new") => false,
        Some("improvement") => true,
        _ => {
            found.add(
                &at(path, "kind"),
                "Invalid discriminator value. Expected 'new' | 'improvement'".into(),
                true,
            );
            return Value::Null;
        }
    };
    let mut parsed = Map::new();
    parsed.insert(
        "kind".into(),
        json!(if improvement { "improvement" } else { "new" }),
    );
    if improvement {
        let target = string(
            found,
            &at(path, "target"),
            fields.get("target"),
            &Text {
                min: Some(1),
                ..PLAIN
            },
        );
        parsed.insert("target".into(), target);
    }
    let slug_pattern = |slug: &str| {
        (!slug_shaped(slug)).then(|| {
            "must be lowercase letters and digits with single hyphens between them".to_owned()
        })
    };
    parsed.insert(
        "slug".into(),
        string(
            found,
            &at(path, "slug"),
            fields.get("slug"),
            &Text {
                max: Some(SLUG_MAX),
                then: &[&slug_pattern],
                ..PLAIN
            },
        ),
    );
    parsed.insert(
        "name".into(),
        string(
            found,
            &at(path, "name"),
            fields.get("name"),
            &trimmed(1, 80),
        ),
    );
    let one_line = |text: &str| {
        text.contains(['\r', '\n'])
            .then(|| "must be one line".to_owned())
    };
    parsed.insert(
        "description".into(),
        string(
            found,
            &at(path, "description"),
            fields.get("description"),
            &Text {
                then: &[&one_line],
                ..trimmed(1, DESCRIPTION_MAX)
            },
        ),
    );
    let scope_path = at(path, "scope");
    let scope = match object(found, &scope_path, fields.get("scope")) {
        Some(scope) => {
            let kind = one_of(
                found,
                &at(&scope_path, "kind"),
                scope.get("kind"),
                &SCOPE_KINDS,
            );
            let id = string(
                found,
                &at(&scope_path, "id"),
                scope.get("id"),
                &Text {
                    min: Some(1),
                    ..PLAIN
                },
            );
            json!({ "kind": kind, "id": id })
        }
        None => Value::Null,
    };
    parsed.insert("scope".into(), scope);
    let evidence_path = at(path, "evidence");
    let evidence = match object(found, &evidence_path, fields.get("evidence")) {
        Some(evidence) => {
            let entry_ids = ids(
                found,
                &at(&evidence_path, "entryIds"),
                evidence.get("entryIds"),
                Some(1),
            );
            let item_ids = ids(
                found,
                &at(&evidence_path, "itemIds"),
                evidence.get("itemIds"),
                None,
            );
            json!({ "entryIds": entry_ids, "itemIds": item_ids })
        }
        None => Value::Null,
    };
    parsed.insert("evidence".into(), evidence);
    let sections: Vec<Box<Check>> = SKILL_PROPOSAL_SECTIONS
        .iter()
        .map(|section| {
            Box::new(move |body: &str| {
                let held =
                    core_memory_rs::port::has_skill_section(body.to_owned(), (*section).to_owned())
                        .unwrap_or(false);
                (!held).then(|| format!("has no \"## {section}\" section"))
            }) as Box<Check>
        })
        .collect();
    let sections: Vec<&Check> = sections.iter().map(|check| check.as_ref()).collect();
    parsed.insert(
        "body".into(),
        string(
            found,
            &at(path, "body"),
            fields.get("body"),
            &Text {
                then: &sections,
                ..trimmed(1, SKILL_BODY_MAX)
            },
        ),
    );
    Value::Object(parsed)
}

/// `skillProposalsAnswerSchema(given, facts)`: at most three proposals, each for the scope it was
/// asked about, its evidence entries it was given and the items those came from, an improvement
/// under its target's slug, and no slug twice. `source_items` is each given entry's item (`None`
/// for one with none).
pub fn skill_proposals(
    given: &[Value],
    scope: &Value,
    source_items: Vec<(String, Option<String>)>,
) -> AnswerSchema {
    let known = known_of(given);
    let (scope_kind, scope_id) = (
        scope["kind"].as_str().unwrap_or_default().to_owned(),
        scope["id"].as_str().unwrap_or_default().to_owned(),
    );
    let json = top(
        json!({
            "skills": { "maxItems": MAX_PROPOSALS, "type": "array", "items": { "oneOf": [proposal_json(false), proposal_json(true)] } },
        }),
        &["skills"],
    );
    schema(json, move |answer| {
        let mut found = Found::default();
        let Some(fields) = object(&mut found, &[], Some(answer)) else {
            return found.finish(Value::Null);
        };
        let skills = array(
            &mut found,
            &["skills".to_owned()],
            fields.get("skills"),
            None,
            Some(MAX_PROPOSALS),
            &proposal,
        );
        let parsed = json!({ "skills": skills });
        if !found.aborted(0) {
            let mut slugs: HashSet<String> = HashSet::new();
            for (index, skill) in parsed["skills"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let path = vec!["skills".to_owned(), index.to_string()];
                let slug = skill["slug"].as_str().unwrap_or_default();
                if slugs.contains(slug) {
                    found.add(
                        &at(&path, "slug"),
                        format!("proposes \"{slug}\" twice"),
                        false,
                    );
                }
                slugs.insert(slug.to_owned());
                if skill["kind"] == "improvement" && skill["target"].as_str() != Some(slug) {
                    let target = skill["target"].as_str().unwrap_or_default();
                    found.add(
                        &at(&path, "slug"),
                        format!("is an improvement to \"{target}\", so its slug is \"{target}\""),
                        false,
                    );
                }
                let entry_ids = texts(&skill["evidence"]["entryIds"]);
                let unknown: Vec<&str> = entry_ids
                    .iter()
                    .copied()
                    .filter(|id| !known.contains(*id))
                    .collect();
                if !unknown.is_empty() {
                    found.add(
                        &[path.clone(), vec!["evidence".into(), "entryIds".into()]].concat(),
                        format!("names entries it was not given: {}", unknown.join(", ")),
                        false,
                    );
                }
                if skill["scope"]["kind"].as_str() != Some(scope_kind.as_str())
                    || skill["scope"]["id"].as_str() != Some(scope_id.as_str())
                {
                    found.add(
                        &at(&path, "scope"),
                        format!("is not the scope it was asked about, {scope_kind} {scope_id}"),
                        false,
                    );
                }
                let items: HashSet<&str> = entry_ids
                    .iter()
                    .filter_map(|id| {
                        source_items
                            .iter()
                            .find(|(entry, _)| entry == id)
                            .and_then(|(_, item)| item.as_deref())
                    })
                    .collect();
                let strangers: Vec<&str> = texts(&skill["evidence"]["itemIds"])
                    .into_iter()
                    .filter(|id| !items.contains(id))
                    .collect();
                if !strangers.is_empty() {
                    found.add(
                        &[path.clone(), vec!["evidence".into(), "itemIds".into()]].concat(),
                        format!(
                            "names items its evidence entries did not come from: {}",
                            strangers.join(", ")
                        ),
                        false,
                    );
                }
            }
        }
        found.finish(parsed)
    })
}
