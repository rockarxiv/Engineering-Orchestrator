//! The Rust port of `packages/engine/src/refineGraph.ts`: the graph half of checking a
//! decomposition before any item is created.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `detectCycle` and
//! `formatCyclePath` are dag-rs's ports, called directly.

#![forbid(unsafe_code)]

/// dag-rs's port, compiled into this crate from its own source rather than linked as a
/// dependency: both crates' generated bindings export the same wasm wire functions
/// (`rustAnythingWireMemory`, `rustAnythingWireIn`, `rustAnythingWireOut`), and wasm-bindgen
/// refuses a module that exports a name twice.
#[path = "../../dag-rs/src/port.rs"]
pub mod dag;

use dag::{detect_cycle, format_cycle_path};
use eo_js::{Js, Kind};
use serde_json::{Value, json};

/// `typeof entry === "number" ? entry : entry.story`.
fn index_of(entry: &Js<'_>) -> Result<Value, String> {
    if let Kind::Number(_) = entry.kind() {
        return Ok(entry.to_value());
    }
    Ok(entry.get("story")?.to_value())
}

/// `child.depends_on.map(indexOf)`.
fn depends_on(child: &Js<'_>) -> Result<Vec<Value>, String> {
    let entries = child.get("depends_on")?;
    entries
        .array_for("map", "child.depends_on")?
        .iter()
        .map(|entry| index_of(&Js::of(entry)))
        .collect()
}

/// `${value}` in a template literal.
fn text(value: &Value) -> String {
    Js::of(value).to_js_string()
}

/// Port of `validateRefineGraph` (`packages/engine/src/refineGraph.ts:42`).
pub fn validate_refine_graph(children: Value) -> Result<Value, String> {
    let children = Js::of(&children);
    let list = children.array_for("forEach", "children")?;
    let count = list.len();
    let mut problems: Vec<String> = Vec::new();

    for (index, child) in list.iter().enumerate() {
        let child = Js::of(child);
        for depends_on_index in depends_on(&child)? {
            let dep = Js::of(&depends_on_index);
            let title = || -> Result<String, String> { Ok(text(&child.get("title")?.to_value())) };
            if dep.to_number() >= count as f64 {
                let there = if count == 1 {
                    "is only 1 child".to_string()
                } else {
                    format!("are only {count} children")
                };
                problems.push(format!(
                    "children[{index}] (\"{}\") depends_on index {}, but there {there} (valid indices: 0-{}).",
                    title()?,
                    text(&depends_on_index),
                    eo_js::number_to_string(count as f64 - 1.0),
                ));
            } else if dep.strict_eq(&Js::owned(json!(index))) {
                problems.push(format!(
                    "children[{index}] (\"{}\") depends on itself.",
                    title()?
                ));
            }
        }
    }

    if !problems.is_empty() {
        let error: Vec<String> = problems
            .iter()
            .map(|problem| format!("- {problem}"))
            .collect();
        return Ok(json!({ "ok": false, "error": error.join("\n") }));
    }

    // Indices are known valid now, so they can stand in as node ids.
    let mut edges: Vec<Value> = Vec::new();
    for (index, child) in list.iter().enumerate() {
        for depends_on_index in depends_on(&Js::of(child))? {
            edges.push(
                json!({ "itemId": index.to_string(), "dependsOnId": text(&depends_on_index) }),
            );
        }
    }

    let cycle = detect_cycle(Value::Array(edges))?;
    if let Value::Array(cycle) = cycle {
        let readable = cycle
            .iter()
            .map(|id| {
                let id = text(id);
                let title = match child_at(list, eo_js::string_to_number(&id)) {
                    Some(child) => Js::of(child).get("title")?.to_value(),
                    None => Value::Null,
                };
                let title = if Js::of(&title).is_nullish() {
                    "?".to_string()
                } else {
                    text(&title)
                };
                Ok(Value::String(format!("children[{id}] (\"{title}\")")))
            })
            .collect::<Result<Vec<Value>, String>>()?;
        let path = Js::owned(format_cycle_path(Value::Array(readable))?).to_js_string();
        return Ok(
            json!({ "ok": false, "error": format!("- The dependencies form a cycle: {path}") }),
        );
    }

    Ok(json!({ "ok": true }))
}

/// `children[n]?.…` for a number `n`: an element only at an integer index in range.
fn child_at(list: &[Value], n: f64) -> Option<&Value> {
    if n.fract() != 0.0 || n < 0.0 {
        return None;
    }
    list.get(n as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(title: &str, deps: Value) -> Value {
        json!({ "title": title, "depends_on": deps })
    }

    #[test]
    fn a_valid_graph_is_ok() {
        let children = json!([
            child("A", json!([])),
            child("B", json!([0, { "story": 0 }]))
        ]);
        assert_eq!(
            validate_refine_graph(children).unwrap(),
            json!({ "ok": true })
        );
    }

    #[test]
    fn dangling_and_self_edges_are_named() {
        let out = validate_refine_graph(json!([child("A", json!([0, 3]))])).unwrap();
        assert_eq!(
            out["error"],
            json!(
                "- children[0] (\"A\") depends on itself.\n- children[0] (\"A\") depends_on index 3, but there is only 1 child (valid indices: 0-0)."
            )
        );
    }

    #[test]
    fn a_cycle_is_a_readable_path() {
        let out =
            validate_refine_graph(json!([child("A", json!([1])), child("B", json!([0]))])).unwrap();
        assert_eq!(
            out["error"],
            json!(
                "- The dependencies form a cycle: children[0] (\"A\") → children[1] (\"B\") → children[0] (\"A\")"
            )
        );
        assert!(validate_refine_graph(Value::Null).is_err());
    }
}
