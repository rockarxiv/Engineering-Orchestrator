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
//! So what a reference calls turns on the order ajv compiles and runs schemas in. In two cases
//! it does not:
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
//! An anchor set somewhere other than the root, for a name some reference uses, is read by
//! following that order ([`Anchors`]): the compile walk marks each name as ajv does, compiles a
//! schema whose anchor is not its function's top into a function of its own (`_getValidate`),
//! and notes for each reference whether its name was marked when it was compiled; the
//! validation then sets each name, first come, to the function of the first anchor that runs,
//! and a marked reference calls that. A reference compiled both before and after its name was
//! marked is handed back, as is such a document beside `unevaluatedProperties` or
//! `unevaluatedItems` (which run their context's schemas again, here, to learn what they
//! evaluated) or beside `anyOf`, `$ref` and `additionalProperties` (the one way ajv's `anyOf`
//! stops at a passing branch, where every other runs them all), and any dynamic keyword beside an embedded `$id` (ajv compiles a non-root
//! `$dynamicAnchor`'s schema into a function with the root's base, which resolves that schema's
//! references from somewhere else). What compiling throws is read either way: a reference that
//! is not a fragment, and a keyword's value of the wrong type.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::{Compiled, Compiling, Dialect, Fault, Scope, Walk, ids};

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

/// What a document's dynamic keywords are, looked at everywhere in it (data under `const` and
/// `enum` included, so they say more than they must and never less).
#[derive(Default)]
struct Found {
    dynamic: bool,
    embedded_id: bool,
    unevaluated: bool,
    additional: bool,
    any_of_beside_ref: bool,
    anchors: HashSet<String>,
    references: HashSet<String>,
}

fn found(document: &Value) -> Found {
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
        if fields.contains_key("unevaluatedProperties") || fields.contains_key("unevaluatedItems") {
            found.unevaluated = true;
        }
        if fields.contains_key("additionalProperties") {
            found.additional = true;
        }
        if fields.contains_key("anyOf") && fields.contains_key("$ref") {
            found.any_of_beside_ref = true;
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
    let mut found = Found::default();
    look(document, true, &mut found);
    found
}

/// Whether some reference in `document` uses a name an anchor sets somewhere other than the
/// root: the documents whose references turn on the order ajv compiles and runs them in.
fn anchored_elsewhere(dialect: Dialect, document: &Value, found: &Found) -> bool {
    let at_root = root_anchors(dialect, document);
    found
        .references
        .iter()
        .any(|name| !at_root.contains(name) && found.anchors.contains(name))
}

/// Whether an `anyOf` in `document` may stop at a passing branch under `opts.unevaluated`: only
/// once its schema's props and items are both evaluated (`mergeValidEvaluated`), which only a
/// `$ref` beside it to `additionalProperties` can make so before it runs.
pub(super) fn any_of_may_stop(document: &Value) -> bool {
    let found = found(document);
    found.additional && found.any_of_beside_ref
}

/// Whether `document` holds a dynamic keyword its dialect reads.
pub(super) fn uses_dynamic(dialect: Dialect, document: &Value) -> bool {
    dialect != Dialect::Draft07 && found(document).dynamic
}

/// What the dynamic keywords in `document` ask that is not read here, if anything.
pub(super) fn unread(
    dialect: Dialect,
    document: &Value,
    compiling_only: bool,
) -> Option<&'static str> {
    if dialect == Dialect::Draft07 {
        return None;
    }
    let found = found(document);
    if !found.dynamic {
        return None;
    }
    if found.embedded_id {
        return Some("a dynamic reference or anchor beside an embedded $id");
    }
    if compiling_only {
        return None;
    }
    if !anchored_elsewhere(dialect, document, &found) {
        return None;
    }
    if found.unevaluated {
        return Some(
            "a dynamic reference whose anchor is set below the root, beside unevaluated keywords",
        );
    }
    // `anyOf` stops at a passing branch once its schema's props and items are both evaluated
    // (`mergeValidEvaluated`), which only a `$ref` to `additionalProperties` can do before it.
    (found.additional && found.any_of_beside_ref).then_some(
        "a dynamic reference whose anchor is set below the root, beside anyOf, $ref and additionalProperties",
    )
}

/// The order a document's dynamic references turn on, where they do ([`anchored_elsewhere`]).
pub(super) struct Anchors<'a> {
    /// Whether each dynamic reference (its schema and keyword) was compiled with its name
    /// marked.
    marked: HashMap<(*const Value, &'static str), bool>,
    /// Each schema in the document that sets an anchor, by address.
    schemas: HashMap<*const Value, &'a Value>,
    /// `dynamicAnchors`: the function each name was first set to as the validation ran.
    set: RefCell<HashMap<String, (usize, *const Value)>>,
}

impl<'a> Anchors<'a> {
    /// The order `document` (the first of `scope`'s) turns on, where it turns on one.
    pub(super) fn of(scope: &Scope<'a>, document: &'a Value) -> Option<Self> {
        if scope.dialect == Dialect::Draft07 {
            return None;
        }
        if !anchored_elsewhere(scope.dialect, document, &found(document)) {
            return None;
        }
        let mut walk = Walk::new(scope, document, false);
        walk.schema(0, document).ok()?;
        let marked = walk.marked?;
        let mut schemas = HashMap::new();
        collect(document, &mut schemas);
        Some(Anchors {
            marked,
            schemas,
            set: RefCell::new(HashMap::new()),
        })
    }
}

fn collect<'a>(value: &'a Value, schemas: &mut HashMap<*const Value, &'a Value>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| collect(value, schemas)),
        Value::Object(fields) => {
            if fields.contains_key("$dynamicAnchor") || fields.contains_key("$recursiveAnchor") {
                schemas.insert(std::ptr::from_ref(value), value);
            }
            fields.values().for_each(|value| collect(value, schemas));
        }
        _ => {}
    }
}

/// The anchor `keyword` sets with `value`, if it sets one.
fn anchor_name(keyword: &str, value: &Value) -> Option<String> {
    match (keyword, value) {
        ("$dynamicAnchor", Value::String(name)) => Some(name.clone()),
        ("$recursiveAnchor", Value::Bool(true)) => Some(String::new()),
        _ => None,
    }
}

impl<'a> Scope<'a> {
    /// The dynamic keywords, for any value, in ajv's order: `$dynamicAnchor`, `$dynamicRef`,
    /// `$recursiveAnchor`, `$recursiveRef`. An anchor sets its name to `schema`'s function where
    /// nothing set it first ([`Anchors`]); a reference calls what its name was set to where it
    /// was compiled with the name marked, and the function it runs in otherwise. Without
    /// [`Anchors`], a name the root anchors calls the root.
    ///
    /// Whether the rest of the group for any value runs. Where ajv compiles without
    /// `allErrors`, a reference declares `let valid = false` and, once its call returns,
    /// `let valid = true` in a block of its own, which leaves the first `false`; `cxt.ok(valid)`
    /// then puts every keyword after it in the group under `if (valid)`, and none of them runs.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dynamic_keywords(
        &self,
        doc: usize,
        schema: &Value,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) -> bool {
        if self.dialect == Dialect::Draft07 {
            return true;
        }
        let at = std::ptr::from_ref(schema);
        for keyword in [
            "$dynamicAnchor",
            "$dynamicRef",
            "$recursiveAnchor",
            "$recursiveRef",
        ] {
            let Some(value) = keywords.get(keyword) else {
                continue;
            };
            if let Some(name) = anchor_name(keyword, value) {
                if let Some(anchors) = &self.dynamic {
                    let mut set = anchors.set.borrow_mut();
                    if !set.contains_key(&name) && self.strict.get() > 0 && self.failed_strictly() {
                        // After a failure ajv may not have come to the anchor.
                        self.unsettled.set(true);
                        return false;
                    }
                    set.entry(name).or_insert((doc, at));
                }
                continue;
            }
            let Some(name) = value
                .as_str()
                .and_then(|reference| reference.strip_prefix('#'))
            else {
                continue;
            };
            let target = match &self.dynamic {
                Some(anchors) => anchors
                    .marked
                    .get(&(at, keyword))
                    .copied()
                    .unwrap_or(false)
                    .then(|| anchors.set.borrow().get(name).copied())
                    .flatten()
                    .and_then(|(doc, at)| anchors.schemas.get(&at).map(|schema| (doc, *schema))),
                None => self
                    .anchors
                    .contains(name)
                    .then(|| (0, self.documents[0].1)),
            };
            // A function of its own: its variables start afresh.
            self.in_function(|| {
                self.call(
                    target.unwrap_or_else(|| self.function.get()),
                    data,
                    path,
                    out,
                    depth,
                )
            });
            if self.strict.get() > 0 {
                return false;
            }
        }
        true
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
        let set = self
            .dynamic
            .as_ref()
            .map_or(0, |anchors| anchors.set.borrow().len());
        let running = (
            target.0,
            std::ptr::from_ref(target.1),
            std::ptr::from_ref(data),
            set,
        );
        if !self.active.borrow_mut().insert(running) {
            // Where ajv compiles without `allErrors`, its code stops at the first keyword that
            // fails; this reading runs every keyword, so after a failure ajv may never have come
            // to this call.
            if self.strict.get() > 0 && self.failed_strictly() {
                self.unsettled.set(true);
            } else {
                self.throw(super::STACK_OVERFLOW);
            }
            return false;
        }
        let outer = self.function.replace(target);
        let valid = self.sub(target.0, target.1, data, path, out, depth);
        self.function.set(outer);
        self.active.borrow_mut().remove(&running);
        valid
    }
}

impl<'a> Walk<'_, 'a> {
    /// What compiling a dynamic keyword throws (`KeywordCxt`'s schema type, `dynamicRef`'s
    /// fragment), and the reference's edge for [`Walk::returns_to_itself`]. An anchor marks its
    /// name, and where `schema` is not its function's `top`, compiles it into a function of its
    /// own (`_getValidate`); a reference notes whether its name is marked.
    pub(super) fn dynamic(
        &mut self,
        doc: usize,
        schema: &'a Value,
        keyword: &'static str,
        value: &Value,
        top: bool,
    ) -> Result<(), Compiled> {
        let wrong = |kind: &str| {
            Err(Compiled::Throws(format!(
                "{keyword} value must be [\"{kind}\"]"
            )))
        };
        match keyword {
            "$dynamicAnchor" if !value.is_string() => wrong("string"),
            "$recursiveAnchor" if !value.is_boolean() => wrong("boolean"),
            "$dynamicAnchor" | "$recursiveAnchor" => {
                let Some(name) = anchor_name(keyword, value) else {
                    return Ok(());
                };
                self.marks.insert(name);
                let compiling = Compiling::Anchor {
                    marks: self.marks.len(),
                };
                if !top
                    && self
                        .compiled
                        .insert((std::ptr::from_ref(schema), doc, compiling))
                {
                    let own = schema.get("$async").is_some_and(ids::truthy);
                    let caller = std::mem::replace(&mut self.asynchronous, own);
                    self.top = true;
                    let compiled = self.schema(doc, schema);
                    self.asynchronous = caller;
                    compiled?;
                }
                Ok(())
            }
            "$dynamicRef" | "$recursiveRef" => {
                let Some(reference) = value.as_str() else {
                    return wrong("string");
                };
                let Some(name) = reference.strip_prefix('#') else {
                    return Err(Compiled::Throws(format!(
                        "\"{keyword}\" only supports hash fragment reference"
                    )));
                };
                let now = self.marks.contains(name);
                if let Some(marked) = &mut self.marked
                    && *marked
                        .entry((std::ptr::from_ref(schema), keyword))
                        .or_insert(now)
                        != now
                {
                    self.marked = None;
                }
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
        let functions: std::collections::HashSet<*const Value> =
            self.compiled.iter().map(|(at, _, _)| *at).collect();
        for from in std::mem::take(&mut self.loose) {
            self.edges.entry(from).or_default().extend(&functions);
        }
    }
}
