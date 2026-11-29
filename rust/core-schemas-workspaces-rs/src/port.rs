//! The Rust port of `packages/core/src/schemas/workspaces.ts`: what a workspace is, and how
//! its `config` column is read (KAN-130, EO-299).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). `parseWorkspaceConfig`
//! runs `GitWorkspaceConfigSchema.parse` and `FolderWorkspaceConfigSchema.parse`, so both
//! schemas are ported as zod 4 (`zod@4.6.7`, English locale) runs them: every field checked in
//! the shape's order and every issue kept, unknown keys stripped, defaults for `undefined`, and
//! a failure thrown with the `ZodError`'s message — its issues as `JSON.stringify(issues,
//! null, 2)` writes them. `isAbsoluteHostPath` reads the string alone: it never asks which
//! platform it runs on.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, number_value};
use serde_json::{Map, Value, json};

// recorded-literal: the constant GIT_WORKTREE_KIND from @eo/core
const GIT_WORKTREE_KIND: &str = "git-worktree";
// recorded-literal: the constant FOLDER_KIND from @eo/core
const FOLDER_KIND: &str = "folder";
// recorded-literal: the constant NO_WORKSPACE from @eo/core (NONE_KIND)
const NO_WORKSPACE: &str = "none";
// recorded-literal: the constant STEP_OUTPUTS_INPUT from @eo/core
const STEP_OUTPUTS_INPUT: &str = "outputs";

const CHECK_TIMEOUT_MIN_MINUTES: f64 = 1.0;
const CHECK_TIMEOUT_MAX_MINUTES: f64 = 120.0;
const DEFAULT_CHECK_TIMEOUT_MINUTES: f64 = 10.0;
const CHECK_TIMEOUT_BOUNDS: &str = "A check timeout is a whole number of minutes from 1 to 120.";
const EMPTY_PATH: &str = "An extra writable path cannot be empty.";
const RELATIVE_PATH: &str = "An extra writable path must be absolute, such as /home/me/.local/share/pnpm/store: a relative one would mean wherever a turn started.";

/// `Number.MAX_SAFE_INTEGER`, the bound zod's `.int()` holds an integer to.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const SAFE_NOTE: &str = "Integers must be within the safe integer range.";

/// `String.prototype.trim`.
fn trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

fn absolute(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
        || path.starts_with("\\\\")
}

/// Port of `isAbsoluteHostPath` (`packages/core/src/schemas/workspaces.ts:71`).
pub fn is_absolute_host_path(path: String) -> Result<bool, String> {
    Ok(absolute(&path))
}

/// `for (const x of value)`: an array's elements, a string's code points. (After `rust/dag-rs`.)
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
        _ => Err(format!("TypeError: {expr} is not iterable")),
    }
}

/// Port of `normaliseReviewers` (`packages/core/src/schemas/workspaces.ts:156`).
pub fn normalise_reviewers(entries: Value) -> Result<Value, String> {
    let mut reviewers: Vec<String> = Vec::new();
    for entry in iterate(&Js::of(&entries), "entries")? {
        let entry = Js::of(&entry);
        let Some(text) = entry.as_string() else {
            return entry
                .get("trim")
                .and_then(|_| Err("TypeError: entry.trim is not a function".into()));
        };
        let handle = trim(&text);
        if handle.is_empty() {
            continue;
        }
        if handle.chars().any(|c| is_js_whitespace(c) || c == ',') {
            return Ok(json!({ "ok": false, "problem": format!(
                "\"{handle}\" is not a reviewer EO can ask for: a reviewer is one forge handle — a GitHub login, a GitHub org/team or a GitLab username — with no space or comma in it. Give each reviewer as its own entry."
            ) }));
        }
        if !reviewers.iter().any(|r| r == handle) {
            reviewers.push(handle.to_owned());
        }
    }
    Ok(json!({ "ok": true, "reviewers": reviewers }))
}

/// Port of `stepWorkspaceChoice` (`packages/core/src/schemas/workspaces.ts:321`).
pub fn step_workspace_choice(workspace_id: Value) -> Result<Value, String> {
    let id = Js::of(&workspace_id);
    if id.is_null() {
        return Ok(json!({ "pick": "inherit" }));
    }
    if id.is_str(NO_WORKSPACE) {
        return Ok(json!({ "pick": "none" }));
    }
    Ok(json!({ "pick": "workspace", "workspaceId": id.to_value() }))
}

/// What one field of a workspace schema is.
#[derive(Clone, Copy)]
enum Ty {
    Str,
    Bool,
    /// `CheckTimeoutMinutesSchema`: `z.number().int().min(1).max(120)`, one message for all.
    Timeout,
    /// `z.enum(["github", "gitlab"])`.
    Forge,
    StrList,
    /// `z.array(ExtraWritablePathSchema)`.
    PathList,
}

/// `.default(value)`, or none.
#[derive(Clone, Copy)]
enum Fallback {
    Required,
    Null,
    Str(&'static str),
    Num(f64),
    False,
    Empty,
}

/// One key of a shape: its type, whether `.nullable()`, and its default.
type Field = (&'static str, Ty, bool, Fallback);

const GIT_WORKSPACE_CONFIG: [Field; 15] = [
    ("name", Ty::Str, false, Fallback::Required),
    ("description", Ty::Str, true, Fallback::Null),
    ("repoPath", Ty::Str, false, Fallback::Required),
    ("baseBranch", Ty::Str, false, Fallback::Str("main")),
    ("testCommand", Ty::Str, true, Fallback::Null),
    ("lintCommand", Ty::Str, true, Fallback::Null),
    ("buildCommand", Ty::Str, true, Fallback::Null),
    (
        "checkTimeoutMinutes",
        Ty::Timeout,
        false,
        Fallback::Num(DEFAULT_CHECK_TIMEOUT_MINUTES),
    ),
    ("forgeOpenPr", Ty::Bool, false, Fallback::False),
    ("forgeKind", Ty::Forge, true, Fallback::Null),
    ("forgeRemote", Ty::Str, false, Fallback::Str("origin")),
    ("forgeDraft", Ty::Bool, false, Fallback::False),
    ("forgeTemplatePath", Ty::Str, true, Fallback::Null),
    ("forgeReviewers", Ty::StrList, false, Fallback::Empty),
    ("extraWritablePaths", Ty::PathList, false, Fallback::Empty),
];

const FOLDER_WORKSPACE_CONFIG: [Field; 2] = [
    ("path", Ty::Str, false, Fallback::Required),
    ("perItemSubfolder", Ty::Bool, false, Fallback::False),
];

const FORGE_KINDS: [&str; 2] = ["github", "gitlab"];

/// zod's name for what it received (`util.parsedType`, then the locale's `getTypeName`).
/// (Copied from `rust/core-watch-rs`.)
fn received(v: &Js<'_>) -> String {
    match v.kind() {
        Kind::Undefined => "undefined".into(),
        Kind::Null => "null".into(),
        Kind::Bool(_) => "boolean".into(),
        Kind::Number(n) if n.is_nan() => "NaN".into(),
        Kind::Number(n) if n.is_infinite() => number_to_string(n),
        Kind::Number(_) => "number".into(),
        Kind::String(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(_) => "object".into(),
    }
}

/// The issues one parse collects, each as zod writes it.
struct Issues(Vec<Value>);

impl Issues {
    fn push(&mut self, mut issue: Map<String, Value>, path: &[Value], message: String) {
        issue.insert("path".into(), Value::Array(path.to_vec()));
        issue.insert("message".into(), Value::String(message));
        self.0.push(Value::Object(issue));
    }

    /// `invalid_type`; `message` replaces the locale's sentence where the schema sets one.
    fn invalid_type(&mut self, expected: &str, v: &Js<'_>, path: &[Value], message: Option<&str>) {
        let mut issue = Map::new();
        issue.insert("expected".into(), json!(expected));
        issue.insert("code".into(), json!("invalid_type"));
        let sentence = message.map_or_else(
            || {
                format!(
                    "Invalid input: expected {expected}, received {}",
                    received(v)
                )
            },
            str::to_owned,
        );
        self.push(issue, path, sentence);
    }

    /// A `too_small` or `too_big` issue, its keys in the order zod writes them.
    fn bound(&mut self, pairs: &[(&str, Value)], path: &[Value], message: &str) {
        let issue = pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone()));
        self.push(issue.collect(), path, message.to_owned());
    }
}

fn at(path: &[Value], key: Value) -> Vec<Value> {
    let mut p = path.to_vec();
    p.push(key);
    p
}

/// `CheckTimeoutMinutesSchema` on a number: `.int()` aborts on a fraction, the bounds do not.
fn check_timeout(n: f64, issues: &mut Issues, path: &[Value]) {
    if n.fract() != 0.0 {
        let mut issue = Map::new();
        issue.insert("expected".into(), json!("int"));
        issue.insert("format".into(), json!("safeint"));
        issue.insert("code".into(), json!("invalid_type"));
        issues.push(issue, path, CHECK_TIMEOUT_BOUNDS.into());
        return;
    }
    let safe = |code: &str, key: &'static str, bound: f64| {
        vec![
            ("code", json!(code)),
            (key, number_value(bound)),
            ("note", json!(SAFE_NOTE)),
            ("origin", json!("int")),
            ("inclusive", json!(true)),
        ]
    };
    if n > MAX_SAFE_INTEGER {
        issues.bound(
            &safe("too_big", "maximum", MAX_SAFE_INTEGER),
            path,
            CHECK_TIMEOUT_BOUNDS,
        );
    } else if n < -MAX_SAFE_INTEGER {
        issues.bound(
            &safe("too_small", "minimum", -MAX_SAFE_INTEGER),
            path,
            CHECK_TIMEOUT_BOUNDS,
        );
    }
    let range = |code: &str, key: &'static str, bound: f64| {
        vec![
            ("origin", json!("number")),
            ("code", json!(code)),
            (key, number_value(bound)),
            ("inclusive", json!(true)),
        ]
    };
    if n < CHECK_TIMEOUT_MIN_MINUTES {
        issues.bound(
            &range("too_small", "minimum", 1.0),
            path,
            CHECK_TIMEOUT_BOUNDS,
        );
    }
    if n > CHECK_TIMEOUT_MAX_MINUTES {
        issues.bound(
            &range("too_big", "maximum", 120.0),
            path,
            CHECK_TIMEOUT_BOUNDS,
        );
    }
}

/// `.min(1)`'s issue: `origin` is what `getLengthableOrigin` names.
fn too_short(origin: &str, issues: &mut Issues, path: &[Value]) {
    let pairs = [
        ("origin", json!(origin)),
        ("code", json!("too_small")),
        ("minimum", json!(1)),
        ("inclusive", json!(true)),
    ];
    issues.bound(&pairs, path, EMPTY_PATH);
}

/// `ExtraWritablePathSchema`: trimmed, `.min(1)`, then the refinement. Where the value is no
/// string, `.trim()` and the refinement are skipped, but `.min(1)` still runs on anything with
/// a `length` (zod's `when` guard), comparing it as `length >= 1` does.
fn writable_path(item: &Js<'_>, issues: &mut Issues, path: &[Value]) -> Value {
    let Some(text) = item.as_string() else {
        issues.invalid_type("string", item, path, None);
        match item.kind() {
            Kind::Array(a) if a.is_empty() => too_short("array", issues, path),
            Kind::Object(o) => {
                let length = Js::opt(o.get("length"));
                if !length.is_undefined() && !(length.to_number() >= 1.0) {
                    too_short("unknown", issues, path);
                }
            }
            _ => {}
        }
        return Value::Null;
    };
    let trimmed = trim(&text);
    if trimmed.is_empty() {
        too_short("string", issues, path);
    }
    if !absolute(trimmed) {
        issues.bound(&[("code", json!("custom"))], path, RELATIVE_PATH);
    }
    Value::String(trimmed.to_owned())
}

/// One value parsed as `ty`: its output, with any issues pushed.
fn parse(ty: Ty, v: &Js<'_>, issues: &mut Issues, path: &[Value]) -> Value {
    match (ty, v.kind()) {
        (Ty::Str, Kind::String(_)) | (Ty::Bool, Kind::Bool(_)) => v.to_value(),
        (Ty::Str, _) => {
            issues.invalid_type("string", v, path, None);
            Value::Null
        }
        (Ty::Bool, _) => {
            issues.invalid_type("boolean", v, path, None);
            Value::Null
        }
        (Ty::Timeout, Kind::Number(n)) if n.is_finite() => {
            check_timeout(n, issues, path);
            v.to_value()
        }
        (Ty::Timeout, kind) => {
            let mut issue = Map::new();
            issue.insert("expected".into(), json!("number"));
            issue.insert("code".into(), json!("invalid_type"));
            if matches!(kind, Kind::Number(_)) {
                issue.insert("received".into(), json!(received(v)));
            }
            issues.push(issue, path, CHECK_TIMEOUT_BOUNDS.into());
            Value::Null
        }
        (Ty::Forge, _) if FORGE_KINDS.iter().any(|k| v.is_str(k)) => v.to_value(),
        (Ty::Forge, _) => {
            let mut issue = Map::new();
            issue.insert("code".into(), json!("invalid_value"));
            issue.insert("values".into(), json!(FORGE_KINDS));
            let message = "Invalid option: expected one of \"github\"|\"gitlab\"".to_owned();
            issues.push(issue, path, message);
            Value::Null
        }
        (Ty::StrList | Ty::PathList, Kind::Array(items)) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let item = Js::of(item);
                    let path = at(path, json!(i));
                    if matches!(ty, Ty::PathList) {
                        writable_path(&item, issues, &path)
                    } else {
                        parse(Ty::Str, &item, issues, &path)
                    }
                })
                .collect(),
        ),
        (Ty::StrList | Ty::PathList, _) => {
            issues.invalid_type("array", v, path, None);
            Value::Null
        }
    }
}

/// `schema.parse(raw)`: the output, or the thrown `ZodError`'s message.
fn parse_object(shape: &[Field], raw: &Value) -> Result<Value, String> {
    let raw = Js::of(raw);
    let mut issues = Issues(Vec::new());
    let mut out = Map::new();
    if let Kind::Object(input) = raw.kind() {
        for (key, ty, nullable, fallback) in shape {
            let v = Js::opt(input.get(*key));
            let path = [json!(key)];
            let value = match (v.kind(), fallback) {
                (Kind::Undefined, Fallback::Null) => Value::Null,
                (Kind::Undefined, Fallback::Str(s)) => json!(s),
                (Kind::Undefined, Fallback::Num(n)) => number_value(*n),
                (Kind::Undefined, Fallback::False) => json!(false),
                (Kind::Undefined, Fallback::Empty) => json!([]),
                (Kind::Null, _) if *nullable => Value::Null,
                _ => parse(*ty, &v, &mut issues, &path),
            };
            out.insert((*key).to_owned(), value);
        }
    } else {
        issues.invalid_type("object", &raw, &[], None);
    }
    if issues.0.is_empty() {
        return Ok(Value::Object(out));
    }
    // INFALLIBLE: a JSON value of strings, numbers and arrays always serializes.
    Err(serde_json::to_string_pretty(&issues.0).unwrap_or_default())
}

/// Port of `parseWorkspaceConfig` (`packages/core/src/schemas/workspaces.ts:382`).
pub fn parse_workspace_config(kind: String, raw: Value) -> Result<Value, String> {
    if kind == GIT_WORKTREE_KIND {
        return parse_object(&GIT_WORKSPACE_CONFIG, &raw);
    }
    if kind == FOLDER_KIND {
        return parse_object(&FOLDER_WORKSPACE_CONFIG, &raw);
    }
    Ok(match Js::of(&raw).kind() {
        Kind::Object(_) => raw,
        _ => json!({}),
    })
}

/// Port of `declaredOutputs` (`packages/core/src/schemas/workspaces.ts:402`).
pub fn declared_outputs(inputs: Option<Value>) -> Result<Value, String> {
    let inputs = Js::opt(inputs.as_ref());
    if inputs.is_nullish() {
        return Ok(json!([]));
    }
    let Some(declared) = inputs.get(STEP_OUTPUTS_INPUT)?.as_string() else {
        return Ok(json!([]));
    };
    Ok(Value::Array(
        declared
            .split(['\n', ','])
            .map(trim)
            .filter(|path| !path.is_empty())
            .map(|path| Value::String(path.to_owned()))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths_on_any_platform() {
        for path in ["/a", "C:\\x", "c:/x", "\\\\srv\\share"] {
            assert!(is_absolute_host_path(path.into()).unwrap(), "{path}");
        }
        for path in ["a", "C:x", "\\a", "~/a", ""] {
            assert!(!is_absolute_host_path(path.into()).unwrap(), "{path}");
        }
    }

    #[test]
    fn reviewers_choices_and_outputs() {
        assert_eq!(
            normalise_reviewers(json!([" a ", "", "b", "a"])).unwrap(),
            json!({ "ok": true, "reviewers": ["a", "b"] })
        );
        let out = normalise_reviewers(json!(["a,b"])).unwrap();
        assert_eq!(out["ok"], json!(false));
        assert!(normalise_reviewers(json!([1])).is_err());
        assert_eq!(
            step_workspace_choice(Value::Null).unwrap(),
            json!({ "pick": "inherit" })
        );
        assert_eq!(
            step_workspace_choice(json!("none")).unwrap(),
            json!({ "pick": "none" })
        );
        assert_eq!(
            declared_outputs(Some(json!({ "outputs": "a.md, b.csv\n\n ,c" }))).unwrap(),
            json!(["a.md", "b.csv", "c"])
        );
        assert_eq!(
            declared_outputs(Some(json!({ "outputs": 3 }))).unwrap(),
            json!([])
        );
    }

    #[test]
    fn git_config_parses_with_defaults() {
        let raw = json!({ "repoPath": "/r", "name": "n", "zz": 1, "extraWritablePaths": [" /a "] });
        let out = parse_workspace_config(GIT_WORKTREE_KIND.into(), raw).unwrap();
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"name":"n","description":null,"repoPath":"/r","baseBranch":"main","testCommand":null,"lintCommand":null,"buildCommand":null,"checkTimeoutMinutes":10,"forgeOpenPr":false,"forgeKind":null,"forgeRemote":"origin","forgeDraft":false,"forgeTemplatePath":null,"forgeReviewers":[],"extraWritablePaths":["/a"]}"#
        );
        let out = parse_workspace_config(FOLDER_KIND.into(), json!({ "path": "x", "o": 1 }));
        assert_eq!(
            out.unwrap(),
            json!({ "path": "x", "perItemSubfolder": false })
        );
        let kept = parse_workspace_config("pack".into(), json!({ "k": 1 })).unwrap();
        assert_eq!(kept, json!({ "k": 1 }));
        assert_eq!(
            parse_workspace_config("pack".into(), json!([1])).unwrap(),
            json!({})
        );
    }

    #[test]
    fn git_config_refuses_with_zods_issues() {
        let raw = json!({ "name": "a", "repoPath": "/r", "checkTimeoutMinutes": 0.5, "extraWritablePaths": ["  "] });
        let message = parse_workspace_config(GIT_WORKTREE_KIND.into(), raw).unwrap_err();
        let issues: Value = serde_json::from_str(&message).unwrap();
        assert_eq!(
            issues[0],
            json!({ "expected": "int", "format": "safeint", "code": "invalid_type", "path": ["checkTimeoutMinutes"], "message": CHECK_TIMEOUT_BOUNDS })
        );
        assert_eq!(issues[1]["code"], json!("too_small"));
        assert_eq!(issues[2]["code"], json!("custom"));
        let nan =
            json!({ "name": "a", "repoPath": "/r", "checkTimeoutMinutes": { "$num": "NaN" } });
        let message = parse_workspace_config(GIT_WORKTREE_KIND.into(), nan).unwrap_err();
        assert!(message.contains("\"received\": \"NaN\""));
        let message = parse_workspace_config(FOLDER_KIND.into(), Value::Null).unwrap_err();
        assert!(message.starts_with("[\n  {\n    \"expected\": \"object\","));
    }
}
