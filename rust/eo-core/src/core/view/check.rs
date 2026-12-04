//! The contract's request schemas for `view:publish` and `canvas:*` (`packages/core/src/ipc.ts`,
//! `schemas/viewSnapshot.ts`, `schemas/pageDescriptor.ts`), checked as zod checks them: the same
//! issues, in the same words and order, and the value zod hands the handler (unknown keys
//! dropped, defaults filled in).
//!
//! What zod does that these follow, each held by `apps/shell/tests/fixtures/ported-view.json`:
//!
//! - an object's fields are checked in the schema's order (`extend` puts the new ones last), and
//!   every one is checked whatever the others said;
//! - a string's checks run in the order written (`min`, `max`, `startsWith`, `regex`), each
//!   reported, with lengths in code points (zod's, not `.length`'s UTF-16 units);
//! - an array's elements first; its `max` only when no element failed for being of the wrong
//!   kind (zod skips a check once a non-continuable issue is in);
//! - a record's keys in JavaScript's own order (array indices ascending, then the rest as
//!   written); a key that fails is one "Invalid key in record" and its value is not looked at.

use serde_json::{Map, Value};

use crate::ported::received;

/// One issue: its message, and whether zod would go on checking the value it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Issue {
    message: String,
    aborts: bool,
}

/// Issues, collected as zod collects them.
#[derive(Default)]
struct Issues(Vec<Issue>);

impl Issues {
    fn wrong_kind(&mut self, kind: &str, value: Option<&Value>) {
        self.0.push(Issue {
            message: format!(
                "Invalid input: expected {kind}, received {}",
                received(value)
            ),
            aborts: true,
        });
    }

    fn check(&mut self, message: String) {
        self.0.push(Issue {
            message,
            aborts: false,
        });
    }

    fn aborted_since(&self, start: usize) -> bool {
        self.0[start..].iter().any(|issue| issue.aborts)
    }

    fn into_messages(self) -> Vec<String> {
        self.0.into_iter().map(|issue| issue.message).collect()
    }
}

/// `z.string()` with its checks: `min`, `max`, then `startsWith("/")` when `path` is set.
fn string(issues: &mut Issues, value: Option<&Value>, min: usize, max: usize, path: bool) {
    let Some(Value::String(text)) = value else {
        issues.wrong_kind("string", value);
        return;
    };
    let length = text.chars().count();
    if length < min {
        issues.check(format!(
            "Too small: expected string to have >={min} characters"
        ));
    }
    if length > max {
        issues.check(format!(
            "Too big: expected string to have <={max} characters"
        ));
    }
    if path && !text.starts_with('/') {
        issues.check("Invalid string: must start with \"/\"".to_owned());
    }
}

/// `z.array(element).max(max)`.
fn array(
    issues: &mut Issues,
    value: Option<&Value>,
    max: usize,
    element: impl Fn(&mut Issues, &Value),
) {
    let Some(Value::Array(entries)) = value else {
        issues.wrong_kind("array", value);
        return;
    };
    let start = issues.0.len();
    for entry in entries {
        element(issues, entry);
    }
    if !issues.aborted_since(start) && entries.len() > max {
        issues.check(format!("Too big: expected array to have <={max} items"));
    }
}

/// The keys of an object as `Reflect.ownKeys` lists those of the object `JSON.parse` made: the
/// array indices ascending, then the other keys in the order they were written.
fn js_keys(fields: &Map<String, Value>) -> Vec<&String> {
    let index = |key: &str| -> Option<u32> {
        if key.len() > 1 && key.starts_with('0') {
            return None;
        }
        key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
    };
    let mut indices: Vec<(u32, &String)> = fields
        .keys()
        .filter_map(|key| index(key).map(|n| (n, key)))
        .collect();
    indices.sort_by_key(|(n, _)| *n);
    let mut keys: Vec<&String> = indices.into_iter().map(|(_, key)| key).collect();
    keys.extend(fields.keys().filter(|key| index(key).is_none()));
    keys
}

/// `z.record(z.string().min(1).max(key_max), z.string().min(1).max(value_max))`.
fn record(issues: &mut Issues, value: Option<&Value>, key_max: usize, value_max: usize) {
    let Some(Value::Object(fields)) = value else {
        issues.wrong_kind("record", value);
        return;
    };
    for key in js_keys(fields) {
        let mut key_issues = Issues::default();
        string(
            &mut key_issues,
            Some(&Value::String(key.clone())),
            1,
            key_max,
            false,
        );
        if !key_issues.0.is_empty() {
            issues.0.push(Issue {
                message: "Invalid key in record".to_owned(),
                aborts: true,
            });
            continue;
        }
        string(issues, fields.get(key), 1, value_max, false);
    }
}

/// A record's value as zod returns it: the entries in JavaScript's order.
fn record_value(value: Option<&Value>) -> Value {
    match value {
        Some(Value::Object(fields)) => Value::Object(
            js_keys(fields)
                .into_iter()
                .map(|key| (key.clone(), fields[key].clone()))
                .collect(),
        ),
        _ => Value::Object(Map::new()),
    }
}

/// `CanvasPathSchema`: an address inside the app, as `useLocation` spells it.
const CANVAS_PATH_MAX: usize = 2000;

fn canvas_path(issues: &mut Issues, value: Option<&Value>) {
    string(issues, value, 1, CANVAS_PATH_MAX, true);
}

fn canvas_tabs_issues(issues: &mut Issues, value: Option<&Value>) {
    let Some(Value::Object(fields)) = value else {
        issues.wrong_kind("object", value);
        return;
    };
    array(issues, fields.get("tabs"), 32, |issues, tab| {
        canvas_path(issues, Some(tab));
    });
    canvas_path(issues, fields.get("active"));
}

/// `{ tabs, active }`, the keys zod keeps.
fn canvas_tabs_value(value: &Value) -> Value {
    serde_json::json!({ "tabs": value["tabs"], "active": value["active"] })
}

fn finish(issues: Issues, value: impl FnOnce() -> Value) -> Result<Value, Vec<String>> {
    if issues.0.is_empty() {
        Ok(value())
    } else {
        Err(issues.into_messages())
    }
}

/// `canvas:window`'s payload, `CanvasTabsSchema`.
pub fn canvas_tabs(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut issues = Issues::default();
    canvas_tabs_issues(&mut issues, payload);
    finish(issues, || {
        canvas_tabs_value(payload.unwrap_or(&Value::Null))
    })
}

/// `canvas:open`'s payload, `{ path: CanvasPathSchema }`.
pub fn canvas_open(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    let mut issues = Issues::default();
    canvas_path(&mut issues, fields.get("path"));
    finish(issues, || serde_json::json!({ "path": fields["path"] }))
}

/// `canvas:close`'s payload, `{ restore: CanvasTabsSchema.nullable() }`.
pub fn canvas_close(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    let mut issues = Issues::default();
    let restore = fields.get("restore");
    if restore != Some(&Value::Null) {
        canvas_tabs_issues(&mut issues, restore);
    }
    finish(issues, || {
        serde_json::json!({ "restore": match restore {
            Some(Value::Null) | None => Value::Null,
            Some(tabs) => canvas_tabs_value(tabs),
        } })
    })
}

/// `PageDescriptorSchema`'s `route` and `params`.
fn page(issues: &mut Issues, value: Option<&Value>) {
    let Some(Value::Object(fields)) = value else {
        issues.wrong_kind("object", value);
        return;
    };
    string(issues, fields.get("route"), 1, 200, false);
    if let Some(params) = fields.get("params") {
        record(issues, Some(params), 64, 200);
    }
}

/// The sort's `regex(/^[a-zA-Z0-9_.-]+:(?:asc|desc)$/)`.
fn is_sort(text: &str) -> bool {
    match text.split_once(':') {
        Some((column, direction)) => {
            !column.is_empty()
                && column
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
                && matches!(direction, "asc" | "desc")
        }
        None => false,
    }
}

/// `view:publish`'s payload, `ViewSnapshotSchema`: the snapshot zod hands `publishView`.
pub fn view_snapshot(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    let mut issues = Issues::default();

    // `ViewParametersSchema`: filter, selection, sort.
    let filter = fields.get("filter");
    match filter {
        None | Some(Value::Null) => {}
        Some(Value::Object(filter)) => {
            if let Some(text) = filter.get("text") {
                string(&mut issues, Some(text), 0, 300, false);
            }
            if let Some(facets) = filter.get("facets") {
                record(&mut issues, Some(facets), 40, 200);
            }
        }
        Some(other) => issues.wrong_kind("object", Some(other)),
    }
    if let Some(selection) = fields.get("selection") {
        array(&mut issues, Some(selection), 100, |issues, entry| {
            string(issues, Some(entry), 1, 200, false);
        });
    }
    match fields.get("sort") {
        None | Some(Value::Null) => {}
        Some(sort @ Value::String(text)) => {
            string(&mut issues, Some(sort), 0, 120, false);
            if !is_sort(text) {
                issues.check("A sort is `<column>:asc` or `<column>:desc`.".to_owned());
            }
        }
        Some(other) => issues.wrong_kind("string", Some(other)),
    }
    // Then what `extend` adds: page, unsavedEdits.
    page(&mut issues, fields.get("page"));
    if let Some(edits) = fields.get("unsavedEdits") {
        array(&mut issues, Some(edits), 50, |issues, edit| {
            let Value::Object(edit) = edit else {
                issues.wrong_kind("object", Some(edit));
                return;
            };
            string(issues, edit.get("field"), 1, 120, false);
            string(issues, edit.get("value"), 0, 500, false);
        });
    }

    finish(issues, || {
        let filter = match filter {
            Some(Value::Object(filter)) => serde_json::json!({
                "text": filter.get("text").cloned().unwrap_or_else(|| Value::String(String::new())),
                "facets": record_value(filter.get("facets")),
            }),
            _ => Value::Null,
        };
        let page = &fields["page"];
        let edits = match fields.get("unsavedEdits") {
            Some(Value::Array(edits)) => edits
                .iter()
                .map(|edit| serde_json::json!({ "field": edit["field"], "value": edit["value"] }))
                .collect(),
            _ => Vec::new(),
        };
        serde_json::json!({
            "filter": filter,
            "selection": fields.get("selection").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
            "sort": fields.get("sort").cloned().unwrap_or(Value::Null),
            "page": {
                "route": page["route"],
                "params": record_value(page.get("params")),
            },
            "unsavedEdits": edits,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_record_s_keys_are_in_javascript_s_order() {
        let value = json!({ "b": "1", "10": "2", "a": "3", "2": "4", "01": "5" });
        let Value::Object(fields) = &value else {
            unreachable!()
        };
        assert_eq!(js_keys(fields), ["2", "10", "b", "a", "01"]);
    }

    #[test]
    fn a_sort_is_a_column_and_a_direction() {
        for good in ["title:asc", "a.b_c-d:desc", "9:asc"] {
            assert!(is_sort(good), "{good}");
        }
        for bad in [
            "title",
            ":asc",
            "title:up",
            "ti tle:asc",
            "a:asc:desc",
            "a:ASC",
        ] {
            assert!(!is_sort(bad), "{bad}");
        }
    }

    #[test]
    fn a_snapshot_is_given_its_defaults() {
        assert_eq!(
            view_snapshot(Some(
                &json!({ "page": { "route": "/x" }, "filter": { "text": "t" } })
            )),
            Ok(json!({
                "filter": { "text": "t", "facets": {} },
                "selection": [],
                "sort": null,
                "page": { "route": "/x", "params": {} },
                "unsavedEdits": [],
            }))
        );
    }
}
