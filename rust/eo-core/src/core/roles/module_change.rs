//! A change to a module that already exists, as a card with Apply on it (`roles/moduleChange.ts`,
//! EO-356, EO-418): how the card is drawn, what it is recorded as having been drawn against, and
//! what Apply writes. The rule it serves is that what is applied is what was shown: the card is a
//! diff against the module as it is saved when the card is posted, the hashes of that code and
//! manifest are kept beside it, and Apply refuses when either has moved (as it does when a case
//! the card removes has gone or been edited, EO-499).
//!
//! Drawing a card writes nothing (invariant 8: a change that cannot be shown is a sentence the
//! caller posts as a rejection). Applying one is the module catalog's own save (`saveModule`,
//! `deleteModuleTest`, `putModuleTests`), which files versions and withdraws trial grants and
//! approvals and is not ported yet: each is a question through [`Unported`](crate::core::unported::Unported),
//! inside the one `transaction` the TypeScript opens, so W7d runs them in one. Nothing here
//! touches an item.

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Thrown};
use crate::core::unported::{Deps, is_undefined};
use crate::ported::js::utf16_cmp;

use super::module_manifest;
use super::module_reads::{
    get_module, get_module_test, list_module_tests, paired_with_existing, sha256,
};
use super::{field, template, text};

/// `canonical(value, indent)`: a value as JSON with every object's keys sorted, so two manifests
/// that say the same thing compare equal however each was written.
pub fn canonical(value: &Value, indent: bool) -> String {
    let sorted = sorted(value);
    if indent {
        crate::core::memory::js::stringify_pretty(&sorted)
    } else {
        crate::core::memory::js::stringify(&sorted)
    }
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut entries: Vec<(&String, &Value)> = fields.iter().collect();
            entries.sort_by(|(a, _), (b, _)| utf16_cmp(a, b));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, item)| (key.clone(), sorted(item)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// `withDefaults(manifest)`: the manifest with every default written in, or the value as it is.
fn with_defaults(manifest: &Value) -> Value {
    module_manifest::parse(manifest).unwrap_or_else(|_| manifest.clone())
}

/// `sameManifest(a, b)`.
pub fn same_manifest(a: &Value, b: &Value) -> bool {
    canonical(&with_defaults(a), false) == canonical(&with_defaults(b), false)
}

/// `caseHash(test)`: what a removed case is recorded under.
fn case_hash(test: &Value) -> String {
    let pair = json!([
        field(test, "description").cloned().unwrap_or(Value::Null),
        field(test, "source").cloned().unwrap_or(Value::Null),
    ]);
    sha256(&canonical(&pair, false))
}

/// `changeBaseOf(module)`: the hashes of the code and manifest a card is drawn against.
pub fn change_base_of(module: &Value) -> Value {
    json!({
        "code": sha256(&template(field(module, "code"))),
        "manifest": sha256(&canonical(field(module, "manifest").unwrap_or(&Value::Null), false)),
    })
}

/// A recorded base, read back: `{ code, manifest | null, removes }`.
struct Base {
    code: String,
    manifest: Option<String>,
    removes: Vec<(String, String, String)>,
}

/// `readChangeBase(recorded)`: a bare string is a card from before EO-418, which drew against the
/// code alone.
fn read_change_base(recorded: Option<&Value>) -> Option<Base> {
    match recorded {
        Some(Value::String(code)) if !code.is_empty() => Some(Base {
            code: code.clone(),
            manifest: None,
            removes: Vec::new(),
        }),
        Some(Value::Object(fields)) => {
            let code = match fields.get("code") {
                Some(Value::String(code)) if !code.is_empty() => code.clone(),
                _ => return None,
            };
            let manifest = match fields.get("manifest") {
                Some(Value::String(hash)) if !hash.is_empty() => Some(hash.clone()),
                _ => None,
            };
            let mut removes = Vec::new();
            if let Some(Value::Object(recorded)) = fields.get("removes") {
                for (id, entry) in crate::core::memory::js::js_keys(recorded) {
                    if let (Some(description), Some(hash)) =
                        (text(entry, "description"), text(entry, "case"))
                        && !hash.is_empty()
                        && entry.is_object()
                    {
                        removes.push((id.clone(), description.to_owned(), hash.to_owned()));
                    }
                }
            }
            Some(Base {
                code,
                manifest,
                removes,
            })
        }
        _ => None,
    }
}

// ── The diff ──────────────────────────────────────────────────────

/// `MAX_DIFF_LINES`.
const MAX_DIFF_LINES: usize = 4000;
/// `DIFF_CONTEXT`.
const DIFF_CONTEXT: usize = 3;

/// `fence(text, info)`: a fence the text inside it cannot close.
pub(crate) fn fence(text: &str, info: &str) -> String {
    let mut longest = 2;
    let mut run = 0;
    for character in text.chars() {
        if character == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let ticks = "`".repeat(longest + 1);
    format!("{ticks}{info}\n{text}\n{ticks}")
}

struct Op<'t> {
    tag: char,
    text: &'t str,
    a_line: usize,
    b_line: usize,
}

/// `renderDiff(before, after, whole)`: a unified diff as a ```diff block, or the new text whole
/// past `MAX_DIFF_LINES` a side.
fn render_diff(before: &str, after: &str, label: &str, info: &str) -> String {
    let a: Vec<&str> = before.split('\n').collect();
    let b: Vec<&str> = after.split('\n').collect();
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        return format!("{label}\n\n{}", fence(after, info));
    }
    let width = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let mut ops: Vec<Op<'_>> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            ops.push(Op {
                tag: ' ',
                text: a[i],
                a_line: i + 1,
                b_line: j + 1,
            });
            i += 1;
            j += 1;
        } else if i < a.len()
            && (j == b.len() || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1])
        {
            ops.push(Op {
                tag: '-',
                text: a[i],
                a_line: i + 1,
                b_line: j,
            });
            i += 1;
        } else {
            ops.push(Op {
                tag: '+',
                text: b[j],
                a_line: i,
                b_line: j + 1,
            });
            j += 1;
        }
    }
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.tag != ' ')
        .map(|(index, _)| index)
        .collect();
    if changed.is_empty() {
        return "_No line changes._".to_owned();
    }
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for index in changed {
        let start = index.saturating_sub(DIFF_CONTEXT);
        let end = (index + DIFF_CONTEXT).min(ops.len() - 1);
        match hunks.last_mut() {
            Some(last) if start <= last.1 + 1 => last.1 = last.1.max(end),
            _ => hunks.push((start, end)),
        }
    }
    let body: Vec<String> = hunks
        .into_iter()
        .map(|(start, end)| {
            let slice = &ops[start..=end];
            let first = &slice[0];
            let a_start = if first.tag == '+' {
                first.a_line + 1
            } else {
                first.a_line
            };
            let b_start = if first.tag == '-' {
                first.b_line + 1
            } else {
                first.b_line
            };
            let a_count = slice.iter().filter(|op| op.tag != '+').count();
            let b_count = slice.iter().filter(|op| op.tag != '-').count();
            let mut lines = vec![format!("@@ -{a_start},{a_count} +{b_start},{b_count} @@")];
            lines.extend(slice.iter().map(|op| format!("{}{}", op.tag, op.text)));
            lines.join("\n")
        })
        .collect();
    fence(&body.join("\n"), "diff")
}

/// `renderCodeDiff(before, after)`.
pub fn render_code_diff(before: &str, after: &str) -> String {
    render_diff(before, after, "The whole module after the change:", "js")
}

/// `renderManifestDiff(before, after)`: both written out the same way first.
pub fn render_manifest_diff(before: &Value, after: &Value) -> String {
    render_diff(
        &canonical(&with_defaults(before), true),
        &canonical(&with_defaults(after), true),
        "The whole manifest after the change:",
        "json",
    )
}

// ── Drawing the card ──────────────────────────────────────────────

/// What a change does to a module's test cases beside its code and manifest (`ChangeCases`): the
/// help chat's to say; the scenario chat's change carries none of it.
#[derive(Debug, Clone, Default)]
pub struct ChangeCases {
    pub tests: Vec<Value>,
    pub remove_tests: Vec<String>,
    pub require_cases: bool,
}

impl ChangeCases {
    /// `cases` as the TypeScript is handed it: `{ tests?, removeTests?, requireCases? }`.
    pub fn of(cases: Option<&Value>) -> Self {
        let Some(cases) = cases.filter(|cases| !cases.is_null() && !is_undefined(cases)) else {
            return Self::default();
        };
        Self {
            tests: field(cases, "tests")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            remove_tests: field(cases, "removeTests")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().map(|id| template(Some(id))).collect())
                .unwrap_or_default(),
            require_cases: field(cases, "requireCases") == Some(&Value::Bool(true)),
        }
    }
}

/// `manifestProblems(manifest)`: the issues zod found, each with where it is.
fn manifest_problems(manifest: Option<&Value>) -> Option<String> {
    let issues = module_manifest::parse_given(manifest).err()?;
    Some(
        issues
            .iter()
            .map(|issue| {
                if issue.path.is_empty() {
                    issue.message.clone()
                } else {
                    format!("`{}`: {}", issue.path.join("."), issue.message)
                }
            })
            .collect::<Vec<_>>()
            .join("; "),
    )
}

/// `casesAfter(kept, tests)`.
fn cases_after(kept: &[Value], tests: &[Value]) -> usize {
    kept.len()
        + paired_with_existing(kept, tests)
            .iter()
            .filter(|(_, replaces)| replaces.is_none())
            .count()
}

/// `removalOf(had, removeTests)`: removed (in the order given, each once), unknown ids, kept.
fn removal_of(had: &[Value], remove_tests: &[String]) -> (Vec<Value>, Vec<String>, Vec<Value>) {
    let mut ids: Vec<&String> = Vec::new();
    for id in remove_tests {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let by_id = |id: &str| had.iter().find(|test| text(test, "id") == Some(id));
    let removed: Vec<Value> = ids.iter().filter_map(|id| by_id(id).cloned()).collect();
    let unknown: Vec<String> = ids
        .iter()
        .filter(|id| by_id(id).is_none())
        .map(|id| (*id).clone())
        .collect();
    let kept: Vec<Value> = had
        .iter()
        .filter(|test| {
            !removed
                .iter()
                .any(|gone| text(gone, "id") == text(test, "id"))
        })
        .cloned()
        .collect();
    (removed, unknown, kept)
}

/// `list(entries)`: "a", "a and b", "a, b and c".
fn list(entries: &[String]) -> String {
    match entries {
        [] => "nothing".to_owned(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn source_of(value: &Value) -> Option<&Value> {
    field(value, "source")
}

/// `drawModuleChange(db, module, change, cases)`: the card, `{ ok, body, base }`, or why there is
/// none, `{ ok: false, reason }`. Writes nothing.
pub fn draw_module_change(
    deps: Deps<'_>,
    module: Option<&Value>,
    change: &Value,
    cases: &ChangeCases,
) -> Outcome<Value> {
    let module = match module {
        Some(module) if field(module, "archivedAt") == Some(&Value::Null) => module,
        _ => {
            return Ok(refused(
                "A change to a module was proposed, but the catalog holds no module with that id — it may have been deleted, or the id is not one \
                 `modules_list` gives — so there is nothing to apply it to. Nothing was saved."
                    .to_owned(),
            ));
        }
    };
    let name = template(field(module, "name"));
    // `change.manifest === null`: a change with no `manifest` key at all is not "leave it as it
    // is", and is held to the schema like any other value.
    let given_manifest = field(change, "manifest");
    let proposed_manifest = given_manifest.unwrap_or(&Value::Null);
    if given_manifest != Some(&Value::Null)
        && let Some(invalid) = manifest_problems(given_manifest)
    {
        return Ok(refused(format!(
            "A change to {name} was proposed, but the manifest it carries is not a valid manifest, so there is nothing to apply: {invalid}. \
             Nothing was saved. Ask for the change again and it can be proposed with a manifest that is."
        )));
    }

    let had = list_module_tests(deps.store, &template(field(module, "id")))?;
    let (removed, unknown, kept) = removal_of(&had, &cases.remove_tests);
    if !unknown.is_empty() {
        let what = if unknown.len() == 1 {
            "a test case"
        } else {
            "test cases"
        };
        let ids = unknown
            .iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(refused(format!(
            "A change to {name} was proposed, but it removes {what} {name} does not hold ({ids}) — a case is removed by the id \
             `module_tests_list` gives for this module — so there is nothing to apply. Nothing was saved."
        )));
    }

    let paired = paired_with_existing(&kept, &cases.tests);
    if cases.require_cases && cases_after(&kept, &cases.tests) == 0 {
        let how = if removed.is_empty() {
            format!("{name} has no test cases and it adds none")
        } else {
            "it removes every test case the module has and adds none".to_owned()
        };
        let next = if removed.is_empty() {
            "List at least one case for it in `tests` in the same change."
        } else {
            "Keep at least one case, or list the case that takes their place in the same change."
        };
        return Ok(refused(format!(
            "A change to {name} was proposed, but {how}, so it would leave the module with no test cases and there is nothing to apply: \
             a module with no test cases could not be approved again, since approving it is what runs them. Nothing was saved. {next}"
        )));
    }

    let code = template(field(change, "code"));
    let module_code = template(field(module, "code"));
    let module_manifest = field(module, "manifest").unwrap_or(&Value::Null);
    let code_changed = field(change, "code") != field(module, "code");
    let manifest_changed =
        !proposed_manifest.is_null() && !same_manifest(module_manifest, proposed_manifest);
    let tests_changed = !removed.is_empty()
        || paired.iter().any(|(given, replaces)| match replaces {
            None => true,
            Some(replaces) => !super::same(source_of(replaces), source_of(given)),
        });
    if !code_changed && !manifest_changed && !tests_changed {
        let manifest = if proposed_manifest.is_null() {
            ""
        } else {
            ", the same manifest"
        };
        let tests = if cases.tests.is_empty() {
            ""
        } else {
            ", and test cases it already has"
        };
        return Ok(refused(format!(
            "A change to {name} was proposed, but what it proposes is the module as it is already saved — the same code{manifest}{tests} — so there is nothing to apply."
        )));
    }

    let mut parts = vec![
        format!(
            "**Proposed change to {name}** (`{}`)",
            template(field(module, "slug"))
        ),
        String::new(),
        template(field(change, "summary")),
    ];
    parts.extend([
        String::new(),
        "**Code**".to_owned(),
        String::new(),
        if code_changed {
            render_code_diff(&module_code, &code)
        } else {
            "_The code is left as it is._".to_owned()
        },
    ]);
    parts.extend([
        String::new(),
        "**Manifest**".to_owned(),
        String::new(),
        if manifest_changed {
            render_manifest_diff(module_manifest, proposed_manifest)
        } else {
            "_The manifest is left as it is._".to_owned()
        },
    ]);
    if !cases.tests.is_empty() || !removed.is_empty() {
        let mut lines: Vec<String> = paired
            .iter()
            .map(|(given, replaces)| {
                let description = template(field(given, "description"));
                match replaces {
                    None => format!("- Adds “{description}”"),
                    Some(replaces) if super::same(source_of(replaces), source_of(given)) => {
                        format!("- Keeps “{description}” as it is")
                    }
                    Some(_) => format!("- Replaces “{description}”"),
                }
            })
            .collect();
        for gone in &removed {
            lines.push(format!(
                "- Removes “{}”",
                template(field(gone, "description"))
            ));
        }
        parts.extend([String::new(), "**Test cases**".to_owned(), String::new()]);
        parts.extend(lines);
        parts.extend([
            String::new(),
            "Cases not listed here are kept as they are.".to_owned(),
        ]);
    }
    let saves: Vec<String> = [
        code_changed.then_some("the code"),
        manifest_changed.then_some("the manifest"),
        tests_changed.then_some("the test cases above"),
    ]
    .into_iter()
    .flatten()
    .map(str::to_owned)
    .collect();
    let approved = field(module, "approvedAt") != Some(&Value::Null);
    let withdraws = approved && (code_changed || manifest_changed || tests_changed);
    let tail = if withdraws {
        format!(
            " It also withdraws the module's approval, so steps that run {name} stop until it is approved again."
        )
    } else if !approved {
        " It is not approved now, and stays that way until you approve it.".to_owned()
    } else {
        String::new()
    };
    parts.extend([
        String::new(),
        format!(
            "Nothing is saved until you apply it. Applying saves {}, keeps the code it has now in its history, and re-runs its tests.{tail}",
            list(&saves)
        ),
    ]);

    let mut base = change_base_of(module);
    if !removed.is_empty()
        && let Value::Object(fields) = &mut base
    {
        let removes: Map<String, Value> = removed
            .iter()
            .map(|test| {
                (
                    template(field(test, "id")),
                    json!({
                        "description": field(test, "description").cloned().unwrap_or(Value::Null),
                        "case": case_hash(test),
                    }),
                )
            })
            .collect();
        fields.insert("removes".into(), Value::Object(removes));
    }
    Ok(json!({ "ok": true, "body": parts.join("\n"), "base": base }))
}

fn refused(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

// ── Applying it ───────────────────────────────────────────────────

/// How the transaction's work ended: a value, a test case the change could not write
/// (`ChangeRefused`, rolled back and answered), or a throw (rolled back and rethrown).
enum Ended {
    Done(Value),
    Refused(String),
}

/// `applyModuleChange(db, module, change, recordedBase, cases)`: what the person pressed Apply on,
/// saved, or why nothing was (`{ ok: false, reason }`).
pub fn apply_module_change(
    deps: Deps<'_>,
    module: &Value,
    change: &Value,
    recorded_base: Option<&Value>,
    cases: &ChangeCases,
) -> Outcome<Value> {
    let name = template(field(module, "name"));
    let module_id = template(field(module, "id"));
    let base = read_change_base(recorded_base);
    let now = change_base_of(module);
    let now_code = text(&now, "code").unwrap_or_default();
    let now_manifest = text(&now, "manifest").unwrap_or_default();
    let code_moved = base.as_ref().is_none_or(|base| base.code != now_code);
    let manifest_moved = base
        .as_ref()
        .and_then(|base| base.manifest.as_deref())
        .is_some_and(|manifest| manifest != now_manifest);
    if code_moved || manifest_moved {
        let what = if code_moved && manifest_moved {
            "code and manifest have"
        } else if manifest_moved {
            "manifest has"
        } else {
            "code has"
        };
        return Ok(refused(format!(
            "{name}'s {what} changed since this was proposed, so applying it would overwrite that edit. Ask for the change again against the module as it is now."
        )));
    }

    let mut removing: Vec<String> = Vec::new();
    for id in &cases.remove_tests {
        if !removing.contains(id) {
            removing.push(id.clone());
        }
    }
    let mut moved_cases: Vec<String> = Vec::new();
    for id in &removing {
        let drawn = base
            .as_ref()
            .and_then(|base| base.removes.iter().find(|(held, _, _)| held == id));
        let held = get_module_test(deps.store, id)?;
        let current = held.filter(|held| text(held, "moduleId") == Some(module_id.as_str()));
        match (drawn, current) {
            (None, current) => moved_cases.push(format!(
                "{} was not on the card as it was drawn",
                match current {
                    Some(current) => format!("“{}”", template(field(&current, "description"))),
                    None => format!("the case `{id}`"),
                }
            )),
            (Some((_, description, _)), None) => {
                moved_cases.push(format!("“{description}” has been deleted"));
            }
            (Some((_, description, hash)), Some(current)) => {
                if case_hash(&current) != *hash {
                    moved_cases.push(format!("“{description}” has been edited"));
                }
            }
        }
    }
    if !moved_cases.is_empty() {
        return Ok(refused(format!(
            "{name}'s test cases have changed since this was proposed — {} — so applying it would remove a case nobody saw as it is now. \
             Nothing was saved. Ask for the change again against the module as it is now.",
            list(&moved_cases)
        )));
    }
    if cases.require_cases {
        let left: Vec<Value> = list_module_tests(deps.store, &module_id)?
            .into_iter()
            .filter(|test| {
                !removing
                    .iter()
                    .any(|id| text(test, "id") == Some(id.as_str()))
            })
            .collect();
        if cases_after(&left, &cases.tests) == 0 {
            return Ok(refused(format!(
                "Applying this would leave {name} with no test cases, and a module with none could not be approved again. Nothing was saved."
            )));
        }
    }

    let module_manifest = field(module, "manifest").cloned().unwrap_or(Value::Null);
    let proposed = match field(change, "manifest") {
        Some(Value::Null) => None,
        manifest => match module_manifest::parse_given(manifest) {
            Ok(parsed) => Some(parsed),
            Err(_) => {
                return Ok(refused(format!(
                    "The manifest this change carries is not a valid manifest, so nothing was saved: {}.",
                    manifest_problems(manifest).unwrap_or_default()
                )));
            }
        },
    };
    let manifest_changed = proposed
        .as_ref()
        .is_some_and(|proposed| !same_manifest(&module_manifest, proposed));
    let manifest = match (&proposed, manifest_changed) {
        (Some(proposed), true) => proposed.clone(),
        _ => module_manifest.clone(),
    };
    let code_changed = field(change, "code") != field(module, "code");

    deps.ask("transaction", Vec::new())?;
    let work = || -> Outcome<Ended> {
        let mut input = Map::new();
        for (key, from) in [
            ("id", "id"),
            ("slug", "slug"),
            ("name", "name"),
            ("description", "description"),
        ] {
            if let Some(value) = field(module, from) {
                input.insert(key.into(), value.clone());
            }
        }
        if let Some(code) = field(change, "code") {
            input.insert("code".into(), code.clone());
        }
        input.insert("manifest".into(), manifest.clone());
        for key in ["originalScript", "source"] {
            if let Some(value) = field(module, key) {
                input.insert(key.into(), value.clone());
            }
        }
        let saved = deps.ask("saveModule", vec![Value::Object(input)])?;
        if field(&saved, "ok") != Some(&Value::Bool(true)) {
            return Ok(Ended::Done(refused(template(field(&saved, "reason")))));
        }

        let mut removed = 0;
        for id in &removing {
            let gone = deps.ask("deleteModuleTest", vec![json!(id)])?;
            if gone.is_null() {
                return Ok(Ended::Refused(format!(
                    "the case `{id}` is no longer there to remove."
                )));
            }
            removed += 1;
        }

        let mut written = 0;
        if !cases.tests.is_empty() {
            let before = list_module_tests(deps.store, &module_id)?;
            let put = deps.ask(
                "putModuleTests",
                vec![json!(module_id), Value::Array(cases.tests.clone())],
            )?;
            for each in put.as_array().map(Vec::as_slice).unwrap_or_default() {
                if field(each, "ok") != Some(&Value::Bool(true)) {
                    return Ok(Ended::Refused(template(field(each, "reason"))));
                }
                let test = field(each, "test").unwrap_or(&Value::Null);
                let had = before
                    .iter()
                    .find(|held| super::same(field(held, "id"), field(test, "id")))
                    .and_then(source_of);
                if !super::same(had, source_of(test)) {
                    written += 1;
                }
            }
        }

        let after = match get_module(deps.store, &module_id)? {
            Some(after) => after,
            None => field(&saved, "module").cloned().unwrap_or(Value::Null),
        };
        let was_approved = field(module, "approvedAt") != Some(&Value::Null);
        let now_unapproved = field(&after, "approvedAt") == Some(&Value::Null);
        Ok(Ended::Done(json!({
            "ok": true,
            "module": after,
            "wasApproved": was_approved,
            "approvalWithdrawn": was_approved && now_unapproved,
            "saved": {
                "code": code_changed,
                "manifest": manifest_changed,
                "tests": written,
                "removed": removed,
            },
        })))
    };
    match work() {
        Ok(Ended::Done(value)) => {
            deps.ask("transaction.end", vec![json!("committed")])?;
            Ok(value)
        }
        Ok(Ended::Refused(reason)) => {
            deps.ask("transaction.end", vec![json!("rolledBack")])?;
            Ok(refused(format!(
                "A test case could not be saved with the change, so nothing was: {reason}"
            )))
        }
        Err(Thrown(message)) => {
            deps.ask("transaction.end", vec![json!("rolledBack")])?;
            Err(Thrown(message))
        }
    }
}

/// `appliedChangeNote(applied)`: what a person is told under the card once Apply has run.
pub fn applied_change_note(applied: &Value) -> String {
    if field(applied, "ok") != Some(&Value::Bool(true)) {
        return format!("Not applied. {}", template(field(applied, "reason")));
    }
    let name = template(field(applied, "module").and_then(|module| field(module, "name")));
    let saved = field(applied, "saved").unwrap_or(&Value::Null);
    let truthy = |key: &str| field(saved, key).is_some_and(crate::ported::js::truthy);
    let count = |key: &str| {
        field(saved, key)
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    let tests = count("tests");
    let removed = count("removed");
    let mut what: Vec<String> = Vec::new();
    if truthy("code") {
        what.push("code".to_owned());
    }
    if truthy("manifest") {
        what.push("manifest".to_owned());
    }
    if tests > 0.0 {
        what.push(format!(
            "{} test case{}",
            super::number(tests),
            if tests == 1.0 { "" } else { "s" }
        ));
    }
    let verb = if what.len() == 1 && tests <= 1.0 {
        "is"
    } else {
        "are"
    };
    let approval = if field(applied, "approvalWithdrawn") == Some(&Value::Bool(true)) {
        " Its approval is withdrawn, so steps that run it stop until it is approved again."
    } else if field(applied, "wasApproved").is_some_and(crate::ported::js::truthy) {
        " Its approval stands: the code, the manifest and the test cases it was approved with are unchanged."
    } else {
        " It was not approved before, and is not now."
    };
    let removed_words = (removed > 0.0).then(|| {
        format!(
            "{} test case{} removed",
            super::number(removed),
            if removed == 1.0 { " is" } else { "s are" }
        )
    });
    let done = match (&removed_words, what.is_empty()) {
        (Some(removed), true) => format!("{removed} from {name}"),
        _ => format!(
            "{name}'s {} {verb} saved{}",
            list(&what),
            removed_words
                .as_ref()
                .map_or_else(String::new, |removed| format!(", {removed}"))
        ),
    };
    format!("Applied. {done}, and its tests are re-running.{approval}")
}
