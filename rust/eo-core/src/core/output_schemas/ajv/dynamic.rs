//! `$dynamicRef` and `$recursiveRef`, as `Ajv2020` and `Ajv2019` read them
//! (`vocabularies/dynamic`): not as the specification resolves them, but as ajv's generated code
//! runs them.
//!
//! ajv compiles `$dynamicAnchor: "a"` (and `$recursiveAnchor: true`, the anchor `""`) by marking
//! `a` on the document's root as it goes, and, when the anchor runs, setting `dynamicAnchors.a`
//! to the function it is in, unless something set it first; one `dynamicAnchors` object is
//! handed to every function a validation calls. It compiles `$dynamicRef: "#a"` (and
//! `$recursiveRef`) by asking whether `a` is marked yet: if it is, the reference calls
//! `dynamicAnchors.a` when that is set and the function it is in otherwise; if not, the
//! function it is in, always.
//!
//! So what a reference calls turns on the order ajv compiles and runs schemas in. Two cases do
//! not, and they are the two read here:
//!
//! - **The anchor is on the root.** The root's `$dynamicAnchor` is the first keyword compiled
//!   and the first run (the dynamic keywords lead the keywords for any value), so the name is
//!   marked before any reference to it compiles, and `dynamicAnchors.a` is the root before any
//!   reference runs. Every reference to it calls the root. (A root `$dynamicRef: "#"` beside a
//!   root `$recursiveAnchor: true` runs before the anchor does, and calls the function it is
//!   in: the root, all the same.)
//! - **No schema anywhere sets the anchor.** Nothing marks the name: the reference calls the
//!   function it is in, which is the root's, or that of the `$ref` target ajv compiled it into.
//!
//! An anchor set somewhere other than the root, for a name some reference uses, is handed back
//! ([`unread`]), as is any dynamic keyword beside an embedded `$id` (ajv compiles a non-root
//! `$dynamicAnchor`'s schema into a function with the root's base, which resolves that schema's
//! references from somewhere else). What compiling throws is read either way: a reference that
//! is not a fragment, and a keyword's value of the wrong type.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::{Compiled, Dialect, Fault, Scope, Walk};

/// The dynamic anchors `root` sets as it runs: `$dynamicAnchor`'s name, and `""` for
/// `$recursiveAnchor: true`.
pub(super) fn root_anchors(dialect: Dialect, root: &Value) -> HashSet<String> {
    let mut anchors = HashSet::new();
    if dialect == Dialect::Draft07 {
        return anchors;
    }
    if let Value::Object(keywords) = root {
        if let Some(Value::String(name)) = keywords.get("$dynamicAnchor") {
            anchors.insert(name.clone());
        }
        if keywords.get("$recursiveAnchor") == Some(&Value::Bool(true)) {
            anchors.insert(String::new());
        }
    }
    anchors
}

/// What the dynamic keywords in `document` ask that is not read here, if anything. Everything
/// in the document is looked at, data under `const` and `enum` included, so this refuses more
/// than it must and never less.
pub(super) fn unread(
    dialect: Dialect,
    document: &Value,
    compiling_only: bool,
) -> Option<&'static str> {
    #[derive(Default)]
    struct Found {
        dynamic: bool,
        embedded_id: bool,
        anchors: HashSet<String>,
        references: HashSet<String>,
    }
    fn look(value: &Value, root: bool, found: &mut Found) {
        match value {
            Value::Array(values) => {
                for value in values {
                    look(value, false, found);
                }
            }
            Value::Object(fields) => {
                note(fields, root, found);
                for child in fields.values() {
                    look(child, false, found);
                }
            }
            _ => {}
        }
    }
    fn note(fields: &Map<String, Value>, root: bool, found: &mut Found) {
        if !root && fields.contains_key("$id") {
            found.embedded_id = true;
        }
        for keyword in [
            "$dynamicAnchor",
            "$dynamicRef",
            "$recursiveAnchor",
            "$recursiveRef",
        ] {
            let Some(value) = fields.get(keyword) else {
                continue;
            };
            found.dynamic = true;
            match (keyword, value) {
                ("$dynamicAnchor", Value::String(name)) => {
                    found.anchors.insert(name.clone());
                }
                ("$recursiveAnchor", Value::Bool(true)) => {
                    found.anchors.insert(String::new());
                }
                ("$dynamicRef" | "$recursiveRef", Value::String(reference)) => {
                    if let Some(name) = reference.strip_prefix('#') {
                        found.references.insert(name.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    if dialect == Dialect::Draft07 {
        return None;
    }
    let mut found = Found::default();
    look(document, true, &mut found);
    if !found.dynamic {
        return None;
    }
    if found.embedded_id {
        return Some("a dynamic reference or anchor beside an embedded $id");
    }
    if compiling_only {
        return None;
    }
    let at_root = root_anchors(dialect, document);
    found
        .references
        .iter()
        .any(|name| !at_root.contains(name) && found.anchors.contains(name))
        .then_some("a dynamic reference whose anchor is set somewhere other than the root")
}

impl<'a> Scope<'a> {
    /// The keywords for any value's first two references, in ajv's order: `$dynamicRef`, then
    /// `$recursiveRef`, each calling the root where the root sets its anchor and the function
    /// it runs in otherwise.
    pub(super) fn dynamic_references(
        &self,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        if self.dialect == Dialect::Draft07 {
            return;
        }
        for keyword in ["$dynamicRef", "$recursiveRef"] {
            let Some(name) = keywords
                .get(keyword)
                .and_then(Value::as_str)
                .and_then(|reference| reference.strip_prefix('#'))
            else {
                continue;
            };
            let target = if self.anchors.contains(name) {
                (0, self.documents[0].1)
            } else {
                self.function.get()
            };
            self.call(target, data, path, out, depth);
        }
    }

    /// `callRef`: `target`'s function run on `data`, its errors added to `out`.
    pub(super) fn call(
        &self,
        target: (usize, &'a Value),
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) -> bool {
        let outer = self.function.replace(target);
        let valid = self.sub(target.0, target.1, data, path, out, depth);
        self.function.set(outer);
        valid
    }
}

impl Walk<'_, '_> {
    /// What compiling a dynamic keyword throws (`KeywordCxt`'s schema type, `dynamicRef`'s
    /// fragment), and the reference's edge for [`Walk::returns_to_itself`].
    pub(super) fn dynamic(
        &mut self,
        schema: &Value,
        keyword: &str,
        value: &Value,
    ) -> Result<(), Compiled> {
        let wrong = |kind: &str| {
            Err(Compiled::Throws(format!(
                "{keyword} value must be [\"{kind}\"]"
            )))
        };
        match keyword {
            "$dynamicAnchor" if !value.is_string() => wrong("string"),
            "$recursiveAnchor" if !value.is_boolean() => wrong("boolean"),
            "$dynamicRef" | "$recursiveRef" => {
                let Some(reference) = value.as_str() else {
                    return wrong("string");
                };
                let Some(name) = reference.strip_prefix('#') else {
                    return Err(Compiled::Throws(format!(
                        "\"{keyword}\" only supports hash fragment reference"
                    )));
                };
                if self.scope.anchors.contains(name) {
                    self.edge(schema, self.scope.documents[0].1);
                } else {
                    self.loose.push(std::ptr::from_ref(schema));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// A reference that calls the function it runs in may call any function ajv compiled: its
    /// edges go to every one, which finds each loop it could make and some it cannot.
    pub(super) fn tie_loose(&mut self) {
        let functions: Vec<*const Value> = self.compiled.iter().map(|(at, _)| *at).collect();
        for from in std::mem::take(&mut self.loose) {
            self.edges.entry(from).or_default().extend(&functions);
        }
    }
}
