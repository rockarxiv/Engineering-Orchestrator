//! The Rust port of `apps/desktop/src/main/packs/developer/workspace/stackDecision.ts`: where a
//! dependent story's branch should be cut from, and reading a person's answer to that
//! question. The rest of the directory runs git and stays in TypeScript.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). `gitStateOf` and
//! `jiraStateOf` are `rust/core-itemextensions-rs`'s ports and `unwrapAnswer` is
//! `rust/replies-rs`'s, included rather than rewritten. The one regex, `mentions`'s
//! `(^|[^\w/-])NAME($|[^\w-])` with `/i` and no `u`, folds as JS's `Canonicalize` does.

#![forbid(unsafe_code)]

/// `gitStateOf` and `jiraStateOf`, as `rust/core-itemextensions-rs` ports them.
#[path = "../../core-itemextensions-rs/src/port.rs"]
pub mod item_extensions;

/// `unwrapAnswer`, as `rust/replies-rs` ports it.
#[path = "../../replies-rs/src/port.rs"]
pub mod replies;

use eo_js::{Js, Kind, is_js_whitespace};
use regex::Regex;
use serde_json::{Value, json};

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// The template literal `${value}`.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `gitStateOf(item)[key]` / `jiraStateOf(item)[key]`.
fn state(item: &Js<'_>, git: bool, key: &str) -> Result<Value, String> {
    let item = item.to_value();
    let state = if git {
        item_extensions::git_state_of(item)?
    } else {
        item_extensions::jira_state_of(item)?
    };
    Ok(state.get(key).cloned().unwrap_or(Value::Null))
}

/// Port of `stacksOn` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:64`).
pub fn stacks_on(item: Value, dependency: Value, wait: Option<Value>) -> Result<bool, String> {
    let wait = wait.unwrap_or_else(eo_js::undefined_value);
    stacks(&Js::of(&item), &Js::of(&dependency), &Js::of(&wait))
}

fn stacks(item: &Js<'_>, dependency: &Js<'_>, wait: &Js<'_>) -> Result<bool, String> {
    let field = if wait.is_str("none") {
        return Ok(false);
    } else if wait.is_str("reached") {
        "workspaceId"
    } else {
        "parentId"
    };
    let theirs = dependency.get(field)?;
    Ok(!theirs.is_null() && theirs.strict_eq(&item.get(field)?))
}

/// `joinKeys`: "A" | "A and B" | "A, B, and C".
fn join_keys(items: &[Value], conjunction: &str) -> Result<String, String> {
    let keys = items
        .iter()
        .map(|item| Ok(Js::of(item).get("key")?.to_value()))
        .collect::<Result<Vec<_>, String>>()?;
    let key = |i: usize| tpl(&Js::opt(keys.get(i)));
    Ok(match keys.len() {
        1 => key(0),
        2 => format!("{} {conjunction} {}", key(0), key(1)),
        n => {
            // `keys.slice(0, -1).join(", ")`: `join` writes null and undefined as nothing.
            let init: Vec<String> = keys[..n.saturating_sub(1)]
                .iter()
                .map(|key| {
                    let key = Js::of(key);
                    if key.is_nullish() {
                        String::new()
                    } else {
                        tpl(&key)
                    }
                })
                .collect();
            format!(
                "{}, {conjunction} {}",
                init.join(", "),
                tpl(&Js::opt(n.checked_sub(1).and_then(|i| keys.get(i))))
            )
        }
    })
}

/// `name.toLowerCase()` on one of the names an item goes by; `None` for a null one.
fn name_of(name: &Value) -> Result<Option<String>, String> {
    let name = Js::of(name);
    if name.is_null() {
        return Ok(None);
    }
    match name.as_string() {
        Some(s) => Ok(Some(s)),
        None if name.is_undefined() => {
            Err("TypeError: Cannot read properties of undefined (reading 'toLowerCase')".into())
        }
        None => Err("TypeError: name.toLowerCase is not a function".into()),
    }
}

/// `[item.key, jiraStateOf(item).key, gitStateOf(item).branch]`
fn names_of(item: &Js<'_>) -> Result<[Value; 3], String> {
    Ok([
        item.get("key")?.to_value(),
        state(item, false, "key")?,
        state(item, true, "branch")?,
    ])
}

/// `namesItem`: does `text` name this item, by EO key, linked Jira key, or branch?
fn names_item(text: &Js<'_>, item: &Js<'_>) -> Result<bool, String> {
    let Some(text) = text.as_string() else {
        return Err("TypeError: text.trim is not a function".into());
    };
    let candidate = trim(&text).to_lowercase();
    for name in names_of(item)? {
        if name_of(&name)?.is_some_and(|name| name.to_lowercase() == candidate) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// JS `Canonicalize` for a non-unicode `/i` regex: the simple uppercase when it is one code
/// unit, except that nothing outside ASCII folds into it.
fn canonical(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) if c.len_utf16() == 1 && u.len_utf16() == 1 => {
                    if (c as u32) >= 128 && (u as u32) < 128 {
                        c
                    } else {
                        u
                    }
                }
                _ => c,
            }
        })
        .collect()
}

/// `mentions`: exactly, or as a word inside a sentence.
fn mentions(answer: &str, item: &Js<'_>) -> Result<bool, String> {
    if names_item(&Js::owned(json!(answer)), item)? {
        return Ok(true);
    }
    let folded = canonical(answer);
    for name in names_of(item)? {
        let name = Js::of(&name);
        if name.is_null() {
            continue;
        }
        let Some(name) = name.as_string() else {
            return Err("TypeError: text.replace is not a function".into());
        };
        let word = Regex::new(&format!(
            "(^|[^A-Za-z0-9_/-]){}($|[^A-Za-z0-9_-])",
            regex::escape(&canonical(&name))
        ))
        .map_err(|e| format!("SyntaxError: {e}"))?;
        if word.is_match(&folded) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `{ kind: "stack", dependency: dep.item, branch: dep.branch }`
fn stack(dep: &Js<'_>) -> Result<Value, String> {
    Ok(json!({
        "kind": "stack",
        "dependency": dep.get("item")?.to_value(),
        "branch": dep.get("branch")?.to_value(),
    }))
}

/// `new Set(values ?? []).has(value)`, by SameValueZero.
fn closure_has(closure: &[Value], value: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    closure
        .iter()
        .any(|member| value.strict_eq(&Js::of(member)) || (nan(value) && nan(&Js::of(member))))
}

/// `dominatingDependency`: the one unmerged dependency that depends on every other one.
fn dominating_dependency(open: &[&Value]) -> Result<Option<usize>, String> {
    for (at, candidate) in open.iter().enumerate() {
        let candidate = Js::of(candidate);
        let depends_on = candidate.get("dependsOn")?;
        let closure: Vec<Value> = match depends_on.kind() {
            Kind::Undefined | Kind::Null => Vec::new(),
            Kind::Array(ids) => ids.to_vec(),
            Kind::String(_) => {
                let text = depends_on.as_string().unwrap_or_default();
                text.chars().map(|c| json!(c.to_string())).collect()
            }
            _ => return Err("TypeError: object is not iterable".into()),
        };
        let mut covers = true;
        for (other_at, other) in open.iter().enumerate() {
            if other_at != at && !closure_has(&closure, &Js::of(other).get("item")?.get("id")?) {
                covers = false;
                break;
            }
        }
        if covers {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Port of `resolveStackTarget` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:139`).
pub fn resolve_stack_target(
    item: Value,
    dependencies: Vec<Value>,
    answer: Option<Value>,
) -> Result<Value, String> {
    let item = Js::of(&item);
    let base_branch = state(&item, true, "baseBranch")?;
    if !base_branch.is_null() {
        return Ok(json!({ "kind": "named-base", "branch": base_branch }));
    }

    let mut stackable = Vec::new();
    for dep in &dependencies {
        let js = Js::of(dep);
        if stacks(&item, &js.get("item")?, &js.get("wait")?)? {
            stackable.push(dep);
        }
    }
    let with_state = |name: &str| -> Result<Vec<&Value>, String> {
        let mut kept = Vec::new();
        for dep in &stackable {
            if Js::of(dep).get("mergeState")?.is_str(name) {
                kept.push(*dep);
            }
        }
        Ok(kept)
    };

    let closed = with_state("closed")?;
    if !closed.is_empty() {
        let items = items_of(&closed)?;
        let verb = if closed.len() == 1 { "was" } else { "were" };
        return Ok(json!({
            "kind": "escalate",
            "reason": format!(
                "{} {verb} closed without merging, so EO will not guess what {} should target.",
                join_keys(&items, "and")?,
                tpl(&item.get("key")?)
            ),
            "choices": [],
        }));
    }

    let open = with_state("open")?;
    if open.len() == 1 {
        return stack(&Js::of(open[0]));
    }
    if open.len() > 1 {
        if let Some(at) = dominating_dependency(&open)? {
            return stack(&Js::of(open[at]));
        }
        let answer = answer.unwrap_or_else(eo_js::undefined_value);
        return tied_escalation(&item, &open, &Js::of(&answer));
    }
    Ok(json!({ "kind": "base" }))
}

/// `deps.map((dep) => dep.item)`
fn items_of(deps: &[&Value]) -> Result<Vec<Value>, String> {
    deps.iter()
        .map(|dep| Ok(Js::of(dep).get("item")?.to_value()))
        .collect()
}

/// `tiedEscalation`: genuine siblings, and what a person said about them.
fn tied_escalation(item: &Js<'_>, open: &[&Value], answer: &Js<'_>) -> Result<Value, String> {
    let choices = items_of(open)?;
    let kind = if answer.is_nullish() {
        Js::UNDEFINED
    } else {
        Js::owned(answer.get("kind")?.to_value())
    };

    if kind.is_str("branch") {
        return Ok(json!({ "kind": "branch", "branch": answer.get("branch")?.to_value() }));
    }
    if kind.is_str("dependency") {
        for dep in open {
            let dep = Js::of(dep);
            if names_item(&answer.get("key")?, &dep.get("item")?)? {
                return stack(&dep);
            }
        }
    }

    let names = join_keys(&choices, "and")?;
    let quantifier = if open.len() == 2 {
        "are both"
    } else {
        "are all"
    };
    let head = format!(
        "{names} {quantifier} still open, and none of them builds on the others, so EO does not pick one of equally close dependencies to stack on."
    );
    let rejected = if kind.is_str("unusable") {
        Some(format!(
            "EO could not use \"{}\": {}",
            tpl(&answer.get("answer")?),
            tpl(&answer.get("problem")?)
        ))
    } else if kind.is_str("dependency") {
        Some(format!(
            "EO could not use \"{}\": it is not one of {}'s unmerged dependencies.",
            tpl(&answer.get("key")?),
            tpl(&item.get("key")?)
        ))
    } else {
        None
    };
    let invitation = format!(
        "Reply with the one {} should build on — {} — or with the name of a branch to cut from instead.",
        tpl(&item.get("key")?),
        join_keys(&choices, "or")?
    );
    let reason: Vec<String> = [Some(head), rejected, Some(invitation)]
        .into_iter()
        .flatten()
        .collect();
    Ok(json!({ "kind": "escalate", "reason": reason.join("\n\n"), "choices": choices }))
}

/// `looksLikeItemKey`: `/^[A-Za-z][A-Za-z0-9]*-\d+$/`.
fn looks_like_item_key(text: &str) -> bool {
    let Some((head, digits)) = text.rsplit_once('-') else {
        return false;
    };
    let mut head = head.chars();
    head.next().is_some_and(|c| c.is_ascii_alphabetic())
        && head.all(|c| c.is_ascii_alphanumeric())
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
}

/// `isPlausibleRef`: a subset of `git check-ref-format`'s rules.
fn is_plausible_ref(text: &str) -> bool {
    let length = text.encode_utf16().count();
    !(length == 0
        || length > 255
        || text.contains(is_js_whitespace)
        || text.contains(['~', '^', ':', '?', '*', '[', '\\'])
        || text.contains("..")
        || text.contains("@{")
        || text.contains("//")
        || text.starts_with(['/', '-', '.'])
        || text.ends_with(['/', '.'])
        || text.ends_with(".lock")
        || text.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f))
}

/// Port of `readStackAnswer` (`apps/desktop/src/main/packs/developer/workspace/stackDecision.ts:262`).
pub fn read_stack_answer(text: String, choices: Vec<Value>) -> Result<Value, String> {
    let answer = replies::unwrap_answer(text)?;
    if answer.is_empty() {
        return Ok(Value::Null);
    }
    let mut named = Vec::new();
    for choice in &choices {
        if mentions(&answer, &Js::of(choice))? {
            named.push(choice.clone());
        }
    }
    if named.len() == 1 {
        return Ok(
            json!({ "kind": "dependency", "key": Js::of(&named[0]).get("key")?.to_value() }),
        );
    }
    if named.len() > 1 {
        let problem = format!(
            "it names {}, and EO needs exactly one.",
            join_keys(&named, "and")?
        );
        return Ok(json!({ "kind": "unusable", "answer": answer, "problem": problem }));
    }
    if looks_like_item_key(&answer) {
        return Ok(json!({ "kind": "dependency", "key": answer }));
    }
    if is_plausible_ref(&answer) {
        return Ok(json!({ "kind": "branch", "branch": answer }));
    }
    Ok(json!({
        "kind": "unusable",
        "answer": answer,
        "problem": "it does not name one of the dependencies, and it is not usable as a branch name.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(key: &str, parent: &str) -> Value {
        json!({ "id": key, "key": key, "parentId": parent, "workspaceId": "w", "extensions": {} })
    }

    fn dep(key: &str, state: &str, depends_on: &[&str]) -> Value {
        json!({ "item": story(key, "F"), "branch": format!("eo/{key}"), "mergeState": state, "dependsOn": depends_on })
    }

    #[test]
    fn stacking_follows_the_edge_rule() {
        let (a, b) = (story("A", "F"), story("B", "G"));
        assert!(!stacks_on(a.clone(), b.clone(), None).unwrap());
        assert!(stacks_on(a.clone(), b.clone(), Some(json!("reached"))).unwrap());
        assert!(!stacks_on(a, b, Some(json!("none"))).unwrap());
        assert!(stacks_on(Value::Null, json!({ "parentId": null }), None).is_ok());
    }

    #[test]
    fn targets_resolve() {
        let item = story("C", "F");
        let one = resolve_stack_target(item.clone(), vec![dep("A", "open", &[])], None).unwrap();
        assert_eq!(one["branch"], json!("eo/A"));
        let chain = vec![dep("A", "open", &[]), dep("B", "open", &["A"])];
        assert_eq!(
            resolve_stack_target(item.clone(), chain, None).unwrap()["branch"],
            json!("eo/B")
        );
        let tied = vec![dep("A", "open", &[]), dep("B", "open", &[])];
        let asked = resolve_stack_target(item.clone(), tied.clone(), None).unwrap();
        assert_eq!(asked["kind"], json!("escalate"));
        assert!(
            asked["reason"]
                .as_str()
                .unwrap()
                .contains("A and B are both still open")
        );
        let answered = resolve_stack_target(
            item.clone(),
            tied,
            Some(json!({ "kind": "dependency", "key": " b " })),
        )
        .unwrap();
        assert_eq!(answered["branch"], json!("eo/B"));
        let closed = resolve_stack_target(item, vec![dep("A", "closed", &[])], None).unwrap();
        assert_eq!(closed["choices"], json!([]));
    }

    #[test]
    fn answers_are_read() {
        let choices = vec![story("EO-3", "F"), story("EO-32", "F")];
        let read = |text: &str| read_stack_answer(text.into(), choices.clone()).unwrap();
        assert_eq!(
            read("let's go with eo-32."),
            json!({ "kind": "dependency", "key": "EO-32" })
        );
        assert_eq!(read("EO-3 and EO-32")["kind"], json!("unusable"));
        assert_eq!(read("EO-9"), json!({ "kind": "dependency", "key": "EO-9" }));
        assert_eq!(
            read("`feature/x`"),
            json!({ "kind": "branch", "branch": "feature/x" })
        );
        assert_eq!(read("no idea at all")["kind"], json!("unusable"));
        assert_eq!(read("  "), Value::Null);
        assert_eq!(
            join_keys(&[story("A", "F"), story("B", "F"), story("C", "F")], "or").unwrap(),
            "A, B, or C"
        );
    }
}
