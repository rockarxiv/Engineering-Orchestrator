//! The Rust port of `packages/core/src/itemExtensions.ts`: pack state on an item.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. The two Zod schemas are ported
//! as the `safeParse` they are used through: a plain object, each field checked and
//! defaulted in the schema's order, unknown keys dropped.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Map, Value, json};

// recorded-literal: the constant JIRA_EXTENSION from @eo/core
const JIRA_EXTENSION: &str = "jira";
// recorded-literal: the constant GIT_EXTENSION from @eo/core
const GIT_EXTENSION: &str = "git";
// recorded-literal: the constant REVIEWERS_FROM_REPOSITORY from @eo/core
const REVIEWERS_FROM_REPOSITORY: &str = "repository";

/// A Zod schema, as far as these two use one.
enum Schema {
    Str,
    Bool,
    List(&'static Schema),
    Obj(&'static [(&'static str, Schema)]),
    Nullable(&'static Schema),
    /// `.default(value)`: the value when the input is `undefined`.
    Default(&'static Schema, Option<bool>),
}

use Schema::{Bool, Default, List, Nullable, Obj, Str};

const NULL_STR: Schema = Default(&Nullable(&Str), None);

const JIRA_ITEM_STATE: Schema = Obj(&[
    ("key", NULL_STR),
    ("id", NULL_STR),
    ("sync", Default(&Bool, Some(true))),
    ("pullPending", Default(&Bool, Some(false))),
]);

const GIT_ITEM_STATE: Schema = Obj(&[
    ("branch", NULL_STR),
    ("pullRequest", NULL_STR),
    ("baseBranch", NULL_STR),
    ("namedBranch", Default(&Bool, Some(false))),
    ("attachedAt", NULL_STR),
    ("reference", NULL_STR),
    ("reviewers", Default(&Nullable(&List(&Str)), None)),
    (
        "stackedOn",
        Default(&Nullable(&Obj(&[("itemId", Str), ("commit", Str)])), None),
    ),
    ("restacked", Default(&Bool, Some(false))),
    (
        "pushedHead",
        Default(
            &Nullable(&Obj(&[("commit", Str), ("pushUrl", Nullable(&Str))])),
            None,
        ),
    ),
]);

/// `schema.safeParse(value)`: the data, or `None` where it fails.
fn parse(schema: &Schema, value: &Js<'_>) -> Option<Value> {
    match (schema, value.kind()) {
        (Default(_, fallback), Kind::Undefined) => Some(fallback.map_or(Value::Null, Value::Bool)),
        (Default(inner, _), _) => parse(inner, value),
        (Nullable(_), Kind::Null) => Some(Value::Null),
        (Nullable(inner), _) => parse(inner, value),
        (Str, Kind::String(_)) | (Bool, Kind::Bool(_)) => Some(value.to_value()),
        (List(inner), Kind::Array(a)) => a.iter().map(|v| parse(inner, &Js::of(v))).collect(),
        (Obj(shape), Kind::Object(o)) => shape
            .iter()
            .map(|(key, field)| Some(((*key).to_string(), parse(field, &Js::opt(o.get(*key)))?)))
            .collect::<Option<Map<_, _>>>()
            .map(Value::Object),
        _ => None,
    }
}

/// `Schema.parse({})`: the state of an item nobody has said anything about.
fn defaults(schema: &Schema) -> Value {
    let empty = json!({});
    parse(schema, &Js::of(&empty)).unwrap_or(Value::Null)
}

/// `readJiraState` / `readGitState`.
fn read_state(schema: &Schema, data: &Js<'_>) -> Value {
    if data.is_nullish() {
        return defaults(schema);
    }
    parse(schema, data).unwrap_or_else(|| defaults(schema))
}

/// `item.extensions[extension]`, read as `schema`.
fn state_of(schema: &Schema, item: &Js<'_>, extension: &str) -> Result<Value, String> {
    Ok(read_state(schema, &item.get("extensions")?.get(extension)?))
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object literal, in JS property order.
fn define(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// `...value` in an object literal: own enumerable properties, a string's code units.
fn spread_into(object: &mut Map<String, Value>, value: &Js<'_>) {
    match value.kind() {
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(object, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(object, i.to_string(), v.clone())),
        Kind::String(u) => u.iter().enumerate().for_each(|(i, unit)| {
            let s = String::from_utf16(&[*unit])
                .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
            define(object, i.to_string(), s);
        }),
        _ => {}
    }
}

/// `{ [extension]: { ...defaults, ...state } }`.
fn extension(schema: &Schema, name: &str, state: Option<Value>) -> Value {
    let state = state.unwrap_or_else(|| json!({}));
    let Value::Object(mut slot) = defaults(schema) else {
        return Value::Null;
    };
    spread_into(&mut slot, &Js::of(&state));
    let mut out = Map::new();
    out.insert(name.to_string(), Value::Object(slot));
    Value::Object(out)
}

/// `const { key } = state`, with the error naming `state`.
fn field<'v>(state: &'v Js<'_>, key: &str) -> Result<Js<'v>, String> {
    if state.is_nullish() {
        let what = if state.is_null() { "null" } else { "undefined" };
        return Err(format!(
            "TypeError: Cannot destructure property '{key}' of 'state' as it is {what}."
        ));
    }
    state.get(key)
}

/// Port of `jiraStateOf` (`packages/core/src/itemExtensions.ts:86`).
pub fn jira_state_of(item: Value) -> Result<Value, String> {
    state_of(&JIRA_ITEM_STATE, &Js::of(&item), JIRA_EXTENSION)
}

/// Port of `readJiraState` (`packages/core/src/itemExtensions.ts:91`).
pub fn read_jira_state(data: Value) -> Result<Value, String> {
    Ok(read_state(&JIRA_ITEM_STATE, &Js::of(&data)))
}

/// Port of `isDefaultJiraState` (`packages/core/src/itemExtensions.ts:106`): the value of the
/// `&&` chain, which is `state.sync` itself where that is falsy.
pub fn is_default_jira_state(state: Value) -> Result<Value, String> {
    let state = Js::of(&state);
    if !state.get("key")?.is_null() || !state.get("id")?.is_null() {
        return Ok(Value::Bool(false));
    }
    let sync = state.get("sync")?;
    if !sync.truthy() {
        return Ok(sync.to_value());
    }
    Ok(Value::Bool(!state.get("pullPending")?.truthy()))
}

/// Port of `jiraExtension` (`packages/core/src/itemExtensions.ts:121`).
pub fn jira_extension(state: Option<Value>) -> Result<Value, String> {
    Ok(extension(&JIRA_ITEM_STATE, JIRA_EXTENSION, state))
}

/// Port of `gitStateOf` (`packages/core/src/itemExtensions.ts:307`).
pub fn git_state_of(item: Value) -> Result<Value, String> {
    state_of(&GIT_ITEM_STATE, &Js::of(&item), GIT_EXTENSION)
}

/// Port of `readGitState` (`packages/core/src/itemExtensions.ts:312`).
pub fn read_git_state(data: Value) -> Result<Value, String> {
    Ok(read_state(&GIT_ITEM_STATE, &Js::of(&data)))
}

/// Port of `isDefaultGitState` (`packages/core/src/itemExtensions.ts:325`).
pub fn is_default_git_state(state: Value) -> Result<bool, String> {
    let state = Js::of(&state);
    let names = [
        "branch",
        "pullRequest",
        "baseBranch",
        "namedBranch",
        "attachedAt",
        "reference",
        "reviewers",
        "stackedOn",
        "restacked",
        "pushedHead",
    ];
    let fields = names
        .iter()
        .map(|name| field(&state, name))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(fields.iter().zip(names).all(|(value, name)| {
        if matches!(name, "namedBranch" | "restacked") {
            !value.truthy()
        } else {
            value.is_null()
        }
    }))
}

/// Port of `branchInGit` (`packages/core/src/itemExtensions.ts:351`).
pub fn branch_in_git(state: Value) -> Result<Value, String> {
    let state = Js::of(&state);
    let branch = field(&state, "branch")?;
    let named_branch = field(&state, "namedBranch")?;
    let attached_at = field(&state, "attachedAt")?;
    if branch.is_null() {
        return Ok(Value::Null);
    }
    Ok(if named_branch.truthy() && attached_at.is_null() {
        Value::Null
    } else {
        branch.to_value()
    })
}

/// Port of `namedBranchOf` (`packages/core/src/itemExtensions.ts:361`).
pub fn named_branch_of(state: Value) -> Result<Value, String> {
    let state = Js::of(&state);
    let branch = field(&state, "branch")?;
    let named_branch = field(&state, "namedBranch")?;
    Ok(if named_branch.truthy() {
        branch.to_value()
    } else {
        Value::Null
    })
}

/// Port of `gitExtension` (`packages/core/src/itemExtensions.ts:370`).
pub fn git_extension(state: Option<Value>) -> Result<Value, String> {
    Ok(extension(&GIT_ITEM_STATE, GIT_EXTENSION, state))
}

/// `String.prototype.trim`.
fn trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// `/[~^:?*[\\]/.exec(text)`: the first such character.
fn refused_character(text: &str) -> Option<char> {
    text.chars().find(|c| "~^:?*[\\".contains(*c))
}

/// Whether a code point is `< 0x20` or `0x7f`.
fn has_control(text: &str) -> bool {
    text.chars().any(|c| u32::from(c) < 0x20 || c == '\u{7f}')
}

/// Port of `branchNameProblem` (`packages/core/src/itemExtensions.ts:389`).
pub fn branch_name_problem(name: String) -> Result<Value, String> {
    Ok(branch_problem(&name).map_or(Value::Null, Value::String))
}

fn branch_problem(name: &str) -> Option<String> {
    let text = trim(name);
    if text.is_empty() {
        return Some("A branch name cannot be empty.".into());
    }
    let refused = format!("\"{text}\" is not a branch name git would accept");
    let why = if text.encode_utf16().count() > 255 {
        "it is longer than 255 characters."
    } else if text.chars().any(is_js_whitespace) {
        "it contains a space."
    } else if refused_character(text).is_some() {
        "it contains one of ~ ^ : ? * [ \\."
    } else if ["..", "@{", "//"].iter().any(|s| text.contains(s)) {
        "it contains \"..\", \"@{\" or \"//\"."
    } else if text.starts_with(['/', '-', '.']) {
        "it starts with \"/\", \"-\" or \".\"."
    } else if text.ends_with('/') || text.ends_with('.') || text.ends_with(".lock") {
        "it ends with \"/\", \".\" or \".lock\"."
    } else if has_control(text) {
        "it contains a control character."
    } else {
        return None;
    };
    Some(format!("{refused}: {why}"))
}

/// Port of `referenceProblem` (`packages/core/src/itemExtensions.ts:418`).
pub fn reference_problem(value: String) -> Result<Value, String> {
    Ok(ref_problem(&value).map_or(Value::Null, Value::String))
}

fn ref_problem(value: &str) -> Option<String> {
    let text = trim(value);
    if text.is_empty() {
        return None;
    }
    let refused = format!(
        "\"{text}\" cannot be a Reference, because a Reference has to fit in a git branch name"
    );
    let why = |rest: String| Some(format!("{refused} and {rest}"));
    if text.chars().any(is_js_whitespace) {
        let what = if text.contains(' ') {
            "a space"
        } else {
            "whitespace"
        };
        return why(format!("it contains {what}."));
    }
    if let Some(character) = refused_character(text) {
        return why(format!("it contains \"{character}\"."));
    }
    if let Some(sequence) = ["..", "@{", "//"].iter().find(|s| text.contains(**s)) {
        return why(format!("it contains \"{sequence}\"."));
    }
    // A leading `-` or `/` and a trailing `.` or `/` are ASCII, so one unit is one char.
    if let Some(first) = text.strip_prefix(['-', '/']).map(|_| &text[..1]) {
        return why(format!("it starts with \"{first}\"."));
    }
    if text.ends_with(['.', '/']) {
        return why(format!("it ends with \"{}\".", &text[text.len() - 1..]));
    }
    // Each part between slashes is a path component of the branch, and git
    // takes none that starts with "." or ends with ".lock".
    for part in text.split('/') {
        if part.starts_with('.') {
            return why(format!("its part \"{part}\" starts with \".\"."));
        }
        if part.ends_with(".lock") {
            return why(format!("its part \"{part}\" ends with \".lock\"."));
        }
    }
    if has_control(text) {
        return why("it contains a control character.".into());
    }
    None
}

/// Port of `effectiveReference` (`packages/core/src/itemExtensions.ts:467`).
pub fn effective_reference(item: Value, parent: Option<Value>) -> Result<Value, String> {
    let own = git_state_of(item)?;
    let reference = prop(&own, "reference")?;
    let reference = Js::of(&reference);
    if !reference.is_null() {
        return Ok(json!({ "value": reference.to_value(), "inheritedFrom": null }));
    }
    let parent = Js::opt(parent.as_ref());
    if parent.is_nullish() {
        return Ok(Value::Null);
    }
    let theirs = state_of(&GIT_ITEM_STATE, &parent, GIT_EXTENSION)?;
    let inherited = prop(&theirs, "reference")?;
    let inherited = Js::of(&inherited);
    if inherited.is_null() {
        return Ok(Value::Null);
    }
    Ok(json!({ "value": inherited.to_value(), "inheritedFrom": parent.get("key")?.to_value() }))
}

/// `value[key]`, owned.
fn prop(value: &Value, key: &str) -> Result<Value, String> {
    Ok(Js::of(value).get(key)?.to_value())
}

/// `[...value]`.
fn spread_list(value: &Js<'_>, name: &str) -> Result<Value, String> {
    match value.kind() {
        Kind::Array(a) => Ok(Value::Array(a.to_vec())),
        Kind::String(u) => Ok(Value::Array(
            char::decode_utf16(u.iter().copied())
                .map(|c| match c {
                    Ok(c) => Value::String(c.to_string()),
                    Err(e) => json!({ "$utf16": [e.unpaired_surrogate()] }),
                })
                .collect(),
        )),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// Port of `effectiveReviewers` (`packages/core/src/itemExtensions.ts:510`).
pub fn effective_reviewers(
    item: Value,
    parent: Option<Value>,
    repository_default: Value,
) -> Result<Value, String> {
    let own = git_state_of(item)?;
    let reviewers = prop(&own, "reviewers")?;
    let reviewers = Js::of(&reviewers);
    if !reviewers.is_null() {
        let value = spread_list(&reviewers, "reviewers")?;
        return Ok(json!({ "value": value, "inheritedFrom": null }));
    }
    let parent = Js::opt(parent.as_ref());
    let theirs = if parent.is_nullish() {
        Value::Null
    } else {
        state_of(&GIT_ITEM_STATE, &parent, GIT_EXTENSION)?
    };
    let inherited = if parent.is_nullish() {
        Value::Null
    } else {
        prop(&theirs, "reviewers")?
    };
    let inherited = Js::of(&inherited);
    if !inherited.is_null() && parent.truthy() {
        let value = spread_list(&inherited, "inherited")?;
        return Ok(json!({ "value": value, "inheritedFrom": parent.get("key")?.to_value() }));
    }
    let value = spread_list(&Js::of(&repository_default), "repositoryDefault")?;
    Ok(json!({ "value": value, "inheritedFrom": REVIEWERS_FROM_REPOSITORY }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_parse_with_defaults_and_fall_back() {
        let s = read_jira_state(json!({ "key": "KAN-7", "extra": 1 })).unwrap();
        assert_eq!(
            s,
            json!({ "key": "KAN-7", "id": null, "sync": true, "pullPending": false })
        );
        let bad = read_jira_state(json!({ "key": 7 })).unwrap();
        assert_eq!(bad["key"], Value::Null);
        let g = read_git_state(json!({ "stackedOn": { "itemId": "a", "commit": "c", "x": 1 } }))
            .unwrap();
        assert_eq!(g["stackedOn"], json!({ "itemId": "a", "commit": "c" }));
        let g = read_git_state(json!({ "pushedHead": { "commit": "c" } })).unwrap();
        assert_eq!(g["pushedHead"], Value::Null);
        assert!(jira_state_of(json!({})).is_err());
    }

    #[test]
    fn defaults_and_extensions() {
        assert_eq!(
            is_default_jira_state(json!({ "key": null, "id": null, "sync": 0 })).unwrap(),
            json!(0)
        );
        assert!(is_default_git_state(read_git_state(json!(null)).unwrap()).unwrap());
        let e = jira_extension(Some(json!("x"))).unwrap();
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"jira":{"0":"x","key":null,"id":null,"sync":true,"pullPending":false}}"#
        );
        assert!(branch_in_git(json!(null)).is_err());
        assert_eq!(
            branch_in_git(json!({ "branch": "b", "namedBranch": true, "attachedAt": null }))
                .unwrap(),
            Value::Null
        );
    }

    #[test]
    fn branch_and_reference_problems() {
        assert_eq!(
            branch_problem("  ").as_deref(),
            Some("A branch name cannot be empty.")
        );
        assert_eq!(
            branch_name_problem("feature/x".into()).unwrap(),
            Value::Null
        );
        assert!(branch_problem("a..b").is_some_and(|p| p.contains("\"..\"")));
        assert_eq!(reference_problem(String::new()).unwrap(), Value::Null);
        assert_eq!(
            ref_problem("-x").as_deref(),
            Some(
                "\"-x\" cannot be a Reference, because a Reference has to fit in a git branch name and it starts with \"-\"."
            )
        );
        assert!(ref_problem("a/.b").is_some_and(|p| p.contains("part \".b\"")));
    }

    #[test]
    fn reviewers_inherit_one_level() {
        let item = json!({ "extensions": {} });
        let parent = json!({ "key": "F-1", "extensions": { "git": { "reviewers": ["ann"] } } });
        let out = effective_reviewers(item.clone(), Some(parent), json!(["bob"])).unwrap();
        assert_eq!(out, json!({ "value": ["ann"], "inheritedFrom": "F-1" }));
        let out = effective_reviewers(item.clone(), None, json!(["bob"])).unwrap();
        assert_eq!(
            out,
            json!({ "value": ["bob"], "inheritedFrom": "repository" })
        );
        assert_eq!(effective_reference(item, None).unwrap(), Value::Null);
    }
}
