//! The Rust port of `packages/core/src/schemas/skills.ts`: a skill a person wrote, as it
//! crosses every boundary (EO-105), and the rules about its scope, its authors and its age.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so an input the types
//! never promised answers as the original answers it — a `switch` that matches no case gives
//! `undefined`, `>=` compares as JS compares, and `trim` and `for...of` throw where V8 throws.
//! Strings are handled as UTF-16 code units, so `length` and `trim` count as JS counts.
//! `slugifySkillName` is `rust/core-skillslugs-rs`'s port, included.

#![forbid(unsafe_code)]

/// `slugifySkillName`, as `rust/core-skillslugs-rs` ports it.
#[path = "../../core-skillslugs-rs/src/port.rs"]
pub mod skillslugs;

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, undefined_value};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

// recorded-literal: the constant SKILL_SLUG_MAX_LENGTH from @eo/core
const SKILL_SLUG_MAX_LENGTH: usize = 64;

/// The one filename a supporting file may not take: the body is written there.
const RESERVED_SKILL_FILE: &str = "skill.md";

type Units = Vec<u16>;

/// The JS string a value is, when it is one.
fn units_of(value: &Js<'_>) -> Option<Units> {
    match value.kind() {
        Kind::String(u) => Some(u),
        _ => None,
    }
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// `value === undefined`, as a JSON value.
fn bool_or_undefined(value: Option<bool>) -> Value {
    value.map_or_else(undefined_value, Value::Bool)
}

/// Port of `skillInRunScope` (`packages/core/src/schemas/skills.ts:94`): `undefined` for a
/// scope of no kind it knows, as the `switch` falls through.
pub fn skill_in_run_scope(scope: Value, run: Value) -> Result<Value, String> {
    in_run_scope(&Js::of(&scope), &Js::of(&run)).map(bool_or_undefined)
}

fn in_run_scope(scope: &Js<'_>, run: &Js<'_>) -> Result<Option<bool>, String> {
    let kind = scope.get("kind")?;
    if kind.is_str("global") {
        return Ok(Some(true));
    }
    for (name, key) in [("project", "projectId"), ("workspace", "workspaceId")] {
        if kind.is_str(name) {
            let theirs = run.get(key)?;
            return Ok(Some(
                !theirs.is_null() && scope.get(key)?.strict_eq(&theirs),
            ));
        }
    }
    Ok(None)
}

/// Port of `skillsForRun` (`packages/core/src/schemas/skills.ts:112`).
pub fn skills_for_run(skills: Value, run: Option<Value>) -> Result<Vec<Value>, String> {
    let unscoped = json!({ "projectId": null, "workspaceId": null });
    let run = Js::opt(run.as_ref());
    let run = if run.is_nullish() {
        Js::of(&unscoped)
    } else {
        run
    };
    let skills = Js::of(&skills);
    let kept = skills.filter("skills", |skill| {
        Ok(in_run_scope(&skill.get("scope")?, &run)?.unwrap_or(false))
    })?;
    Ok(kept.into_iter().cloned().collect())
}

/// Port of `skillAuthorLabel` (`packages/core/src/schemas/skills.ts:216`).
pub fn skill_author_label(author: Value) -> Result<Value, String> {
    let author = Js::of(&author);
    let kind = author.get("kind")?;
    let by = |key: &str| -> Result<String, String> { Ok(author.get(key)?.to_js_string()) };
    let label = if kind.is_str("person") {
        "a person".to_string()
    } else if kind.is_str("run") {
        format!("run {}", by("runId")?)
    } else if kind.is_str("consolidation") {
        format!("memory consolidation {}", by("consolidationId")?)
    } else if kind.is_str("agent") {
        format!("system agent {}", by("agentId")?)
    } else if kind.is_str("record") {
        "the organisation's record".to_string()
    } else if kind.is_str("eo") {
        "EO".to_string()
    } else {
        return Ok(undefined_value());
    };
    Ok(Value::String(label))
}

/// Port of `skillVersionActionLabel` (`packages/core/src/schemas/skills.ts:234`).
pub fn skill_version_action_label(action: Value) -> Result<Value, String> {
    let action = Js::of(&action);
    let labels = [
        ("create", "Created"),
        ("edit", "Edited"),
        ("enable", "Switched on"),
        ("disable", "Switched off"),
        ("archive", "Archived"),
        ("restore", "Restored"),
        ("lock", "Locked"),
        ("unlock", "Unlocked"),
        ("sync", "Copied from the record"),
    ];
    let label = labels.iter().find(|(name, _)| action.is_str(name));
    Ok(label.map_or_else(undefined_value, |(_, label)| json!(label)))
}

/// Port of `isAgentSkillAuthor` (`packages/core/src/schemas/skills.ts:258`).
pub fn is_agent_skill_author(author: Value) -> Result<bool, String> {
    let kind = Js::of(&author).get("kind")?.to_value();
    let kind = Js::of(&kind);
    Ok(["run", "consolidation", "agent"]
        .iter()
        .any(|k| kind.is_str(k)))
}

/// Port of `skillAuthorFromActingAgent` (`packages/core/src/schemas/skills.ts:268`).
pub fn skill_author_from_acting_agent(
    acting_agent_id: Option<String>,
) -> Result<serde_json::Value, String> {
    Ok(match acting_agent_id {
        None => json!({ "kind": "person" }),
        Some(id) => json!({ "kind": "agent", "agentId": id }),
    })
}

/// Port of `runsWithoutLoadLabel` (`packages/core/src/schemas/skills.ts:310`).
pub fn runs_without_load_label(runs: f64) -> Result<String, String> {
    let noun = if runs == 1.0 { "run" } else { "runs" };
    Ok(format!(
        "after {} {noun} without a load",
        number_to_string(runs)
    ))
}

/// JS `ToPrimitive` for the values JSON holds. (From `rust/core-policy-rs`.)
fn to_primitive<'v>(v: &Js<'v>) -> Js<'v> {
    match v.kind() {
        Kind::Array(_) | Kind::Object(_) => Js::owned(Value::String(v.to_js_string())),
        _ => v.clone(),
    }
}

/// JS `a >= b`: false whenever a NaN takes part. (From `rust/core-policy-rs`.)
fn ge(a: &Js<'_>, b: &Js<'_>) -> bool {
    let (pa, pb) = (to_primitive(a), to_primitive(b));
    if let (Kind::String(x), Kind::String(y)) = (pa.kind(), pb.kind()) {
        return x >= y;
    }
    pa.to_number() >= pb.to_number()
}

/// Port of `skillBodyOverLimit` (`packages/core/src/schemas/skills.ts:473`).
pub fn skill_body_over_limit(body: String, before: Value, max_chars: f64) -> Result<bool, String> {
    let length = body.encode_utf16().count() as f64;
    if length <= max_chars || max_chars.is_nan() {
        return Ok(false);
    }
    let before = Js::of(&before);
    Ok(before.is_null() || length >= before.get("length")?.to_number())
}

fn ages(skill: &Js<'_>) -> Result<bool, String> {
    Ok(skill.get("createdBy")?.is_str("agent") && !skill.get("locked")?.truthy())
}

/// Port of `skillAgesAutomatically` (`packages/core/src/schemas/skills.ts:482`).
pub fn skill_ages_automatically(skill: Value) -> Result<bool, String> {
    ages(&Js::of(&skill))
}

/// `usage.deliveriesSinceLoad >= ageing[guardrail]`.
fn stretch_reaches(usage: &Value, ageing: &Value, guardrail: &str) -> Result<bool, String> {
    let (usage, ageing) = (Js::of(usage), Js::of(ageing));
    let since = usage.get("deliveriesSinceLoad")?;
    Ok(ge(&since, &ageing.get(guardrail)?))
}

/// Port of `skillState` (`packages/core/src/schemas/skills.ts:487`).
pub fn skill_state(
    skill: serde_json::Value,
    usage: serde_json::Value,
    ageing: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let skill = Js::of(&skill);
    if !skill.get("archivedAt")?.is_null() {
        return Ok(json!("archived"));
    }
    let stale = ages(&skill)? && stretch_reaches(&usage, &ageing, "staleAfterRuns")?;
    Ok(json!(if stale { "stale" } else { "active" }))
}

/// Port of `skillDueForArchive` (`packages/core/src/schemas/skills.ts:493`).
pub fn skill_due_for_archive(
    skill: serde_json::Value,
    usage: serde_json::Value,
    ageing: serde_json::Value,
) -> Result<bool, String> {
    let skill = Js::of(&skill);
    Ok(skill.get("archivedAt")?.is_null()
        && ages(&skill)?
        && stretch_reaches(&usage, &ageing, "archiveAfterRuns")?)
}

/// `value.trim()`, `name` being how the error names the value.
fn trim(value: &Js<'_>, name: &str) -> Result<Units, String> {
    if value.is_nullish() {
        value.get("trim")?;
    }
    let units = units_of(value).ok_or(format!("TypeError: {name}.trim is not a function"))?;
    let ws = |u: &&u16| char::from_u32(u32::from(**u)).is_some_and(is_js_whitespace);
    let start = units.iter().take_while(ws).count();
    let end = units.len() - units[start..].iter().rev().take_while(ws).count();
    Ok(units[start..end].to_vec())
}

/// `for (const item of value)`: an array's elements, a string's code points, a `Set`'s values
/// and a `Map`'s entries (their markers), and a throw for anything else.
fn iterate(value: &Js<'_>, name: &str) -> Result<Vec<Value>, String> {
    let marker = |key: &str| match value.kind() {
        Kind::Object(o) if o.len() == 1 => o.get(key).and_then(Value::as_array).cloned(),
        _ => None,
    };
    match value.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(u) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| match c {
                Ok(c) => Value::String(c.to_string()),
                Err(e) => crate::js::utf16_string(&[e.unpaired_surrogate()]),
            })
            .collect()),
        _ => marker("$set")
            .or_else(|| marker("$map"))
            .ok_or(format!("TypeError: {name} is not iterable")),
    }
}

/// `SKILL_SLUG_PATTERN` (`/^[a-z0-9]+(?:-[a-z0-9]+)*$/`) or `SKILL_FILE_PATH_PATTERN`
/// (`/^[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/`): non-empty runs of `allowed`, one separator
/// between each.
fn joined_runs(value: &[u16], separator: u8, allowed: impl Fn(u8) -> bool) -> bool {
    value
        .split(|u| *u == u16::from(separator))
        .all(|run| !run.is_empty() && run.iter().all(|u| u8::try_from(*u).is_ok_and(&allowed)))
}

/// `filePathProblems`: everything wrong with a supporting file's path, or nothing.
fn file_path_problems(path: &[u16]) -> Vec<String> {
    if path.is_empty() {
        return vec!["A supporting file needs a path.".into()];
    }
    let shown = text(path);
    let mut problems = Vec::new();
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b".-_".contains(&b);
    if !joined_runs(path, b'/', allowed) {
        problems.push(format!("\"{shown}\" cannot be a supporting file's path: use a relative path in letters, digits, dots, hyphens, underscores and forward slashes."));
    }
    if shown
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        problems.push(format!(
            "\"{shown}\" has to stay inside the skill's own folder — no \".\" or \"..\" in it."
        ));
    }
    if shown.to_lowercase() == RESERVED_SKILL_FILE {
        problems.push(format!("\"{shown}\" is the skill's own file — its body is what goes there. Give the supporting file another name."));
    }
    problems
}

/// Port of `readSkillDraft` (`packages/core/src/schemas/skills.ts:635`).
pub fn read_skill_draft(draft: Value) -> Result<Value, String> {
    let draft = Js::of(&draft);
    let mut problems: Vec<String> = Vec::new();

    let name = trim(&draft.get("name")?, "draft.name")?;
    if name.is_empty() {
        problems.push("A skill needs a name.".into());
    }
    let description = trim(&draft.get("description")?, "draft.description")?;
    if description.is_empty() {
        problems.push(
            "A skill needs a description — it is what the model reads to decide whether to use it."
                .into(),
        );
    }
    let body = draft.get("body")?;
    if trim(&body, "body")?.is_empty() {
        problems.push(
            "A skill needs a body — it is what the model reads once it has picked the skill."
                .into(),
        );
    }

    let slug_field = draft.get("slug")?;
    let asked = if slug_field.is_null() {
        Units::new()
    } else {
        trim(&slug_field, "draft.slug")?
    };
    let mut slug = Value::Null;
    if !asked.is_empty() {
        let shown = text(&asked);
        if asked.len() > SKILL_SLUG_MAX_LENGTH {
            problems.push(format!(
                "\"{shown}\" is too long for a slug — {SKILL_SLUG_MAX_LENGTH} characters at most."
            ));
        } else if !joined_runs(&asked, b'-', |b| {
            b.is_ascii_lowercase() || b.is_ascii_digit()
        }) {
            // Suggested rather than applied: the slug is what a model invokes.
            let suggested = skillslugs::slugify_skill_name(shown.clone())?;
            problems.push(format!("\"{shown}\" cannot be a slug: it is the only name a model can invoke, so use lowercase letters and digits with single hyphens between them — \"{suggested}\", for instance."));
        } else {
            slug = crate::js::utf16_string(&asked);
        }
    }

    let mut files = Vec::new();
    let mut seen: HashSet<Units> = HashSet::new();
    for file in iterate(&draft.get("files")?, "draft.files")? {
        let file = Js::of(&file);
        let path = trim(&file.get("path")?, "file.path")?;
        let path_problems = file_path_problems(&path);
        if !path_problems.is_empty() {
            problems.extend(path_problems);
            continue;
        }
        if seen.contains(&path) {
            problems.push(format!(
                "\"{}\" is listed twice — one path holds one file.",
                text(&path)
            ));
            continue;
        }
        let content = file.get("content")?.to_value();
        files.push(json!({ "path": crate::js::utf16_string(&path), "content": content }));
        seen.insert(path);
    }

    if !problems.is_empty() {
        return Ok(json!({ "ok": false, "problems": problems }));
    }
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    out.insert("slug".into(), slug);
    out.insert("name".into(), crate::js::utf16_string(&name));
    out.insert("description".into(), crate::js::utf16_string(&description));
    out.insert("body".into(), body.to_value());
    out.insert("files".into(), Value::Array(files));
    for key in ["disableModelInvocation", "enabled", "scope"] {
        out.insert(key.into(), draft.get(key)?.to_value());
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_take_in_their_runs() {
        let run = json!({ "projectId": "p", "workspaceId": null });
        let scope = |s: Value| skill_in_run_scope(s, run.clone()).unwrap_or_default();
        assert_eq!(scope(json!({ "kind": "global" })), json!(true));
        assert_eq!(
            scope(json!({ "kind": "project", "projectId": "p" })),
            json!(true)
        );
        assert_eq!(
            scope(json!({ "kind": "workspace", "workspaceId": null })),
            json!(false)
        );
        assert_eq!(scope(json!({ "kind": "x" })), undefined_value());
        let skills = json!([{ "scope": { "kind": "global" } }, { "scope": { "kind": "project", "projectId": "p" } }]);
        assert_eq!(skills_for_run(skills.clone(), None).map(|s| s.len()), Ok(1));
        assert_eq!(skills_for_run(skills, Some(run)).map(|s| s.len()), Ok(2));
        assert!(skills_for_run(json!(0), None).is_err());
    }

    #[test]
    fn labels_and_ageing() {
        assert_eq!(
            skill_author_label(json!({ "kind": "run", "runId": 7 })),
            Ok(json!("run 7"))
        );
        assert_eq!(
            skill_version_action_label(json!("sync")),
            Ok(json!("Copied from the record"))
        );
        assert_eq!(
            runs_without_load_label(1.0).as_deref(),
            Ok("after 1 run without a load")
        );
        assert_eq!(
            skill_body_over_limit("abc".into(), json!(null), 2.0),
            Ok(true)
        );
        assert_eq!(
            skill_body_over_limit("abc".into(), json!("abcd"), 2.0),
            Ok(false)
        );
        assert!(skill_body_over_limit("abc".into(), undefined_value(), 2.0).is_err());
        let agent = json!({ "createdBy": "agent", "locked": false, "archivedAt": null });
        let usage = json!({ "deliveriesSinceLoad": 20 });
        let ageing = json!({ "staleAfterRuns": 20, "archiveAfterRuns": 50 });
        assert_eq!(
            skill_state(agent.clone(), usage.clone(), ageing.clone()),
            Ok(json!("stale"))
        );
        assert_eq!(skill_due_for_archive(agent, usage, ageing), Ok(false));
    }

    #[test]
    fn drafts_are_read_whole() {
        let draft = json!({ "slug": " Deep Review ", "name": " n ", "description": "d", "body": "b",
            "files": [{ "path": "a.md", "content": "1" }, { "path": "a.md" }, { "path": "SKILL.md" }] });
        let read = read_skill_draft(draft).unwrap_or_default();
        assert_eq!(read["ok"], json!(false));
        assert_eq!(read["problems"].as_array().map(Vec::len), Some(3));
        let fine = json!({ "slug": null, "name": " n ", "description": "d", "body": "b", "files": new_set() });
        let read = read_skill_draft(fine).unwrap_or_default();
        assert_eq!(
            (read["name"].clone(), read["files"][0]["path"].clone()),
            (json!("n"), json!("x"))
        );
        assert!(
            read_skill_draft(json!({ "name": 1 })).is_err_and(|e| e.contains("draft.name.trim"))
        );
    }

    fn new_set() -> Value {
        json!({ "$set": [{ "path": " x ", "content": "" }] })
    }
}
