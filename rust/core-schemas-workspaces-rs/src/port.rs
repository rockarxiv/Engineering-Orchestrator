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

use eo_js::{Js, Kind, is_js_whitespace, number_to_string};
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
const CHECK_TIMEOUT_BOUNDS: &str = "A check timeout is a whole number of minutes from 1 to 120.";
const EMPTY_PATH: &str = "An extra writable path cannot be empty.";
const RELATIVE_PATH: &str = "An extra writable path must be absolute, such as /home/me/.local/share/pnpm/store: a relative one would mean wherever a turn started.";

/// `Number.MAX_SAFE_INTEGER`, the bound zod's `.int()` holds an integer to.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `String.prototype.trim`.
fn trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// `path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\")`.
fn absolute(path: &str) -> bool {
    let drive = matches!(path.as_bytes(), [l, b':', b'\\' | b'/', ..] if l.is_ascii_alphabetic());
    path.starts_with('/') || drive || path.starts_with("\\\\")
}

/// Port of `isAbsoluteHostPath` (`packages/core/src/schemas/workspaces.ts:71`).
pub fn is_absolute_host_path(path: String) -> Result<bool, String> {
    Ok(absolute(&path))
}

/// `for (const x of value)`: an array's elements, a string's code points.
fn iterate(value: &Js<'_>, expr: &str) -> Result<Vec<Value>, String> {
    match (value.kind(), value.as_string()) {
        (Kind::Array(a), _) => Ok(a.to_vec()),
        (_, Some(s)) => Ok(s.chars().map(|c| json!(c.to_string())).collect()),
        _ => Err(format!("TypeError: {expr} is not iterable")),
    }
}

/// Port of `normaliseReviewers` (`packages/core/src/schemas/workspaces.ts:156`).
pub fn normalise_reviewers(entries: Value) -> Result<Value, String> {
    let mut reviewers: Vec<String> = Vec::new();
    for entry in iterate(&Js::of(&entries), "entries")? {
        let entry = Js::of(&entry);
        let Some(text) = entry.as_string() else {
            let missing = entry.get("trim").map(|_| ());
            return missing.and(Err("TypeError: entry.trim is not a function".into()));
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

/// One key of a shape: its name; its type (`string`, `boolean`, `timeout` for
/// `CheckTimeoutMinutesSchema`, `forge` for `z.enum(["github", "gitlab"])`, `strings`, and
/// `paths` for `z.array(ExtraWritablePathSchema)`); whether `.nullable()`; its `.default()`, as
/// JSON.
type Field = (&'static str, &'static str, bool, Option<&'static str>);

const GIT_WORKSPACE_CONFIG: [Field; 15] = [
    ("name", "string", false, None),
    ("description", "string", true, Some("null")),
    ("repoPath", "string", false, None),
    ("baseBranch", "string", false, Some("\"main\"")),
    ("testCommand", "string", true, Some("null")),
    ("lintCommand", "string", true, Some("null")),
    ("buildCommand", "string", true, Some("null")),
    // DEFAULT_CHECK_TIMEOUT_MINUTES
    ("checkTimeoutMinutes", "timeout", false, Some("10")),
    ("forgeOpenPr", "boolean", false, Some("false")),
    ("forgeKind", "forge", true, Some("null")),
    ("forgeRemote", "string", false, Some("\"origin\"")),
    ("forgeDraft", "boolean", false, Some("false")),
    ("forgeTemplatePath", "string", true, Some("null")),
    ("forgeReviewers", "strings", false, Some("[]")),
    ("extraWritablePaths", "paths", false, Some("[]")),
];

const FOLDER_WORKSPACE_CONFIG: [Field; 2] = [
    ("path", "string", false, None),
    ("perItemSubfolder", "boolean", false, Some("false")),
];

const FORGE_KINDS: [&str; 2] = ["github", "gitlab"];

/// zod's name for what it received (`util.parsedType`, then the locale's `getTypeName`).
/// (After `rust/core-watch-rs`.)
fn received(v: &Js<'_>) -> String {
    match v.kind() {
        Kind::Undefined => "undefined".into(),
        Kind::Null => "null".into(),
        Kind::Bool(_) => "boolean".into(),
        Kind::Number(n) if !n.is_finite() => number_to_string(n),
        Kind::Number(_) => "number".into(),
        Kind::String(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(_) => "object".into(),
    }
}

/// The issues one parse collects, each as zod writes it.
struct Issues(Vec<Value>);

impl Issues {
    /// One issue: its leading keys spelled `key=value;…` in zod's order (a value that reads
    /// as JSON is that JSON, any other a string), then `path` and `message`.
    fn add(&mut self, keys: &str, path: &[Value], message: &str) {
        let mut issue = Map::new();
        for (k, v) in keys.split(';').filter_map(|pair| pair.split_once('=')) {
            issue.insert(
                k.into(),
                serde_json::from_str(v).unwrap_or_else(|_| json!(v)),
            );
        }
        issue.insert("path".into(), Value::Array(path.to_vec()));
        issue.insert("message".into(), json!(message));
        self.0.push(Value::Object(issue));
    }

    /// `invalid_type`, in the locale's sentence.
    fn invalid_type(&mut self, expected: &str, v: &Js<'_>, path: &[Value]) {
        let got = received(v);
        let m = format!("Invalid input: expected {expected}, received {got}");
        self.add(&format!("expected={expected};code=invalid_type"), path, &m);
    }

    /// `.min(1)`'s issue: `origin` is what `getLengthableOrigin` names.
    fn too_short(&mut self, origin: &str, path: &[Value]) {
        let keys = format!("origin={origin};code=too_small;minimum=1;inclusive=true");
        self.add(&keys, path, EMPTY_PATH);
    }
}

/// `CheckTimeoutMinutesSchema` on a finite number: `.int()` aborts on a fraction and holds an
/// integer to the safe range; the bounds do not abort.
fn check_timeout(n: f64, issues: &mut Issues, path: &[Value]) {
    let mut refuse = |keys: String| issues.add(&keys, path, CHECK_TIMEOUT_BOUNDS);
    if n.fract() != 0.0 {
        return refuse("expected=int;format=safeint;code=invalid_type".into());
    }
    let side = |big: bool| ["too_small;minimum", "too_big;maximum"][usize::from(big)];
    if n.abs() > MAX_SAFE_INTEGER {
        let (code, bound) = (side(n > 0.0), MAX_SAFE_INTEGER.copysign(n));
        let note = "note=Integers must be within the safe integer range.";
        refuse(format!(
            "code={code}={bound};{note};origin=int;inclusive=true"
        ));
    }
    let (min, max) = (CHECK_TIMEOUT_MIN_MINUTES, CHECK_TIMEOUT_MAX_MINUTES);
    for (big, outside, bound) in [(false, n < min, min), (true, n > max, max)] {
        if outside {
            let code = side(big);
            refuse(format!("origin=number;code={code}={bound};inclusive=true"));
        }
    }
}

/// `ExtraWritablePathSchema`: trimmed, `.min(1)`, then the refinement. Where the value is no
/// string, `.trim()` and the refinement are skipped, but `.min(1)` still runs on anything with
/// a `length` (zod's `when` guard), comparing it as `length >= 1` does.
fn writable_path(item: &Js<'_>, issues: &mut Issues, path: &[Value]) -> Value {
    let Some(text) = item.as_string() else {
        issues.invalid_type("string", item, path);
        let length = match item.kind() {
            Kind::Array(a) => Js::owned(json!(a.len())),
            Kind::Object(o) => Js::opt(o.get("length")),
            _ => Js::UNDEFINED,
        };
        let n = length.to_number();
        if !length.is_undefined() && (n.is_nan() || n < 1.0) {
            let array = matches!(item.kind(), Kind::Array(_));
            issues.too_short(["unknown", "array"][usize::from(array)], path);
        }
        return Value::Null;
    };
    let trimmed = trim(&text);
    if trimmed.is_empty() {
        issues.too_short("string", path);
    }
    if !absolute(trimmed) {
        issues.add("code=custom", path, RELATIVE_PATH);
    }
    Value::String(trimmed.to_owned())
}

/// One value parsed as `ty`: its output, with any issues pushed.
fn parse(ty: &str, v: &Js<'_>, issues: &mut Issues, path: &[Value]) -> Value {
    let expected = match (ty, v.kind()) {
        ("string", Kind::String(_)) | ("boolean", Kind::Bool(_)) => return v.to_value(),
        ("forge", _) if FORGE_KINDS.iter().any(|k| v.is_str(k)) => return v.to_value(),
        ("timeout", Kind::Number(n)) if n.is_finite() => {
            check_timeout(n, issues, path);
            return v.to_value();
        }
        ("strings" | "paths", Kind::Array(items)) => {
            let each = |(i, item)| {
                let (item, path) = (Js::of(item), [path, &[json!(i)]].concat());
                match ty {
                    "paths" => writable_path(&item, issues, &path),
                    _ => parse("string", &item, issues, &path),
                }
            };
            return Value::Array(items.iter().enumerate().map(each).collect());
        }
        ("timeout", kind) => {
            let nan = matches!(kind, Kind::Number(_));
            let received = if nan {
                format!(";received={}", received(v))
            } else {
                String::new()
            };
            let keys = format!("expected=number;code=invalid_type{received}");
            issues.add(&keys, path, CHECK_TIMEOUT_BOUNDS);
            return Value::Null;
        }
        ("forge", _) => {
            let keys = format!("code=invalid_value;values={}", json!(FORGE_KINDS));
            let m = "Invalid option: expected one of \"github\"|\"gitlab\"";
            issues.add(&keys, path, m);
            return Value::Null;
        }
        ("strings" | "paths", _) => "array",
        (ty, _) => ty,
    };
    issues.invalid_type(expected, v, path);
    Value::Null
}

/// `schema.parse(raw)`: the output, or the thrown `ZodError`'s message.
fn parse_object(shape: &[Field], raw: &Value) -> Result<Value, String> {
    let raw = Js::of(raw);
    let mut issues = Issues(Vec::new());
    let mut out = Map::new();
    if let Kind::Object(input) = raw.kind() {
        for (key, ty, nullable, fallback) in shape {
            let v = Js::opt(input.get(*key));
            let value = match (v.kind(), fallback) {
                // INFALLIBLE: each default above is JSON.
                (Kind::Undefined, Some(d)) => serde_json::from_str(d).unwrap_or_default(),
                (Kind::Null, _) if *nullable => Value::Null,
                _ => parse(ty, &v, &mut issues, &[json!(key)]),
            };
            out.insert((*key).to_owned(), value);
        }
    } else {
        issues.invalid_type("object", &raw, &[]);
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
    let paths = declared
        .split(['\n', ','])
        .map(trim)
        .filter(|p| !p.is_empty());
    Ok(paths.map(|p| json!(p)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(raw: Value) -> Value {
        let out = parse_workspace_config(GIT_WORKTREE_KIND.into(), raw);
        out.unwrap_or_else(|e| serde_json::from_str(&e).unwrap())
    }

    #[test]
    fn paths_reviewers_choices_and_outputs() {
        let yes = ["/a", "C:\\x", "c:/x", "\\\\s\\h"];
        assert!(yes.iter().all(|p| absolute(p)));
        assert!(!["a", "C:x", "\\a", "~/a", ""].iter().any(|p| absolute(p)));
        let out = normalise_reviewers(json!([" a ", "", "b", "a"]));
        assert_eq!(out.unwrap()["reviewers"], json!(["a", "b"]));
        assert_eq!(normalise_reviewers(json!(["a,b"])).unwrap()["ok"], false);
        assert!(normalise_reviewers(json!([1])).is_err());
        let inherit = step_workspace_choice(json!(null)).unwrap();
        assert_eq!(inherit["pick"], "inherit");
        let outputs = declared_outputs(Some(json!({ "outputs": "a, b\n\n ,c" })));
        assert_eq!(outputs.unwrap(), json!(["a", "b", "c"]));
    }

    #[test]
    fn configs_parse_with_defaults_or_refuse_as_zod_does() {
        let raw = json!({ "repoPath": "/r", "name": "n", "z": 1, "extraWritablePaths": [" /a "] });
        let out = git(raw);
        assert_eq!(out.as_object().map(Map::len), Some(15));
        assert_eq!(out["checkTimeoutMinutes"], 10);
        assert_eq!(out["extraWritablePaths"], json!(["/a"]));
        let raw = json!({ "name": "a", "repoPath": "/r", "checkTimeoutMinutes": 0.5, "extraWritablePaths": ["  ", []] });
        let issues = git(raw);
        let codes: Vec<&Value> = (0..5).map(|i| &issues[i]["code"]).collect();
        let want = [
            "invalid_type",
            "too_small",
            "custom",
            "invalid_type",
            "too_small",
        ];
        assert_eq!(codes, want);
        assert_eq!(issues[0]["format"], "safeint");
        assert_eq!(issues[4]["origin"], "array");
        let big = git(json!({ "name": "a", "repoPath": "/r", "checkTimeoutMinutes": 1e300 }));
        assert_eq!(big[0]["maximum"], 9_007_199_254_740_991_i64);
        assert_eq!(big[1]["maximum"], 120);
        let raw =
            json!({ "name": "a", "repoPath": "/r", "checkTimeoutMinutes": { "$num": "NaN" } });
        assert_eq!(git(raw)[0]["received"], "NaN");
        let folder = parse_workspace_config(FOLDER_KIND.into(), json!({ "path": "x", "o": 1 }));
        assert_eq!(folder.unwrap()["perItemSubfolder"], false);
        let message = parse_workspace_config(FOLDER_KIND.into(), Value::Null).unwrap_err();
        assert!(message.starts_with("[\n  {\n    \"expected\": \"object\","));
        let other = parse_workspace_config("p".into(), json!([1]));
        assert_eq!(other.unwrap(), json!({}));
    }
}
