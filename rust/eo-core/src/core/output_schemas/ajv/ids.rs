//! `$id` and `$anchor`, as `ajv@8.20.0` registers and resolves them: `getSchemaRefs` and
//! `_addSchema` (`lib/compile/resolve.ts`, `lib/core.ts`) when the document is added, and
//! `resolveRef`, `resolve`, `resolveSchema` and `getJsonPointer` (`lib/compile/index.ts`) when a
//! `$ref` is compiled. Each is read here as ajv writes it, quirks included: `prefixItems` is not
//! walked for ids (`json-schema-traverse` does not know it), an anchor is registered in every
//! dialect, a pointer through `properties` or `definitions` keeps its base, a reference through a
//! nested document's root that is itself only a `$ref` recurses until JavaScript's stack runs out,
//! and a schema reached through an anchor of a document with no `$id` keeps the referrer's base.
//!
//! A URI is resolved as `fast-uri` resolves it only where the two cannot differ: `http` and
//! `https` with a lower-case host and a path, relative paths with no dot segments, and fragments
//! of plain characters. Anything else — a query, a port, `..`, `%`, an upper-case host, `urn:` —
//! is left to the backend ([`Compiled::Unknown`]), as is a reference into the meta-schemas ajv
//! registers (`json-schema.org`) and anything JavaScript would throw a `TypeError` over.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::{Compiled, Dialect, OBJECT_PROTOTYPE, has_rules_but_ref};

/// `this.refs[...]`: the document itself, or where in it (`#/…`) an id or anchor points.
enum Target {
    Root,
    Path(String),
}

/// What resolving a URI comes to: a schema and the base it is compiled with, nothing, or
/// something not read here.
pub(super) type Resolved<'a> = Result<Option<(&'a Value, String)>, &'static str>;

/// `json-schema-traverse`'s keyword lists.
const ARRAY_KEYWORDS: [&str; 4] = ["items", "allOf", "anyOf", "oneOf"];
const PROPS_KEYWORDS: [&str; 5] = [
    "$defs",
    "definitions",
    "properties",
    "patternProperties",
    "dependencies",
];
const SKIP_KEYWORDS: [&str; 18] = [
    "default",
    "enum",
    "const",
    "required",
    "maximum",
    "minimum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "multipleOf",
    "maxLength",
    "minLength",
    "pattern",
    "format",
    "maxItems",
    "minItems",
    "uniqueItems",
    "maxProperties",
    "minProperties",
];

/// `getJsonPointer`'s `PREVENT_SCOPE_CHANGE`.
const PREVENT_SCOPE_CHANGE: [&str; 5] = [
    "properties",
    "patternProperties",
    "enum",
    "dependencies",
    "definitions",
];

/// Whether the document names an `$id` or an `$anchor` anywhere: the documents read through a
/// [`Registry`] rather than as one resource with no base.
pub(super) fn needed(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields
            .iter()
            .any(|(key, child)| key == "$id" || key == "$anchor" || needed(child)),
        Value::Array(items) => items.iter().any(needed),
        _ => false,
    }
}

/// A document's ids and anchors, and the bases its schemas are compiled with, interned so a
/// walk can carry one as an index.
pub(super) struct Registry<'a> {
    root: &'a Value,
    /// `root.baseId`.
    root_base: String,
    refs: HashMap<String, Target>,
    local: HashMap<String, &'a Value>,
    dialect: Dialect,
    /// Each base a schema is compiled with, and the schema (if any) that base was resolved for,
    /// whose own `$id` it already holds (a compiled reference's top, which ajv does not update).
    bases: RefCell<Vec<(String, Option<*const Value>)>>,
}

/// JavaScript's truthiness, for `schema.$id` and `schema.$ref`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

/// `normalizeId`: a trailing `#` or `#/` dropped.
fn normalize_id(id: &str) -> &str {
    id.strip_suffix("#/")
        .or_else(|| id.strip_suffix('#'))
        .unwrap_or(id)
}

/// The part before the fragment.
fn without_fragment(uri: &str) -> &str {
    uri.split_once('#').map_or(uri, |(before, _)| before)
}

fn plain_fragment(fragment: &str) -> bool {
    fragment
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.~$/-".contains(c))
}

fn plain_segments(path: &str) -> bool {
    path.split('/').all(|segment| {
        segment != "."
            && segment != ".."
            && segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.~-".contains(c))
    }) && !path.contains("//")
}

/// `http(s)://host/path`, as `fast-uri` serialises it unchanged; the length of its origin.
fn absolute(uri: &str) -> Option<usize> {
    let rest = uri
        .strip_prefix("https://")
        .or_else(|| uri.strip_prefix("http://"))?;
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    let path = &rest[slash..];
    let plain_host = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    (plain_host && plain_segments(&path[1..])).then_some(uri.len() - rest.len() + slash)
}

/// `fast-uri`'s `resolve(base, reference)`, where it cannot differ from RFC 3986's.
fn uri_resolve(base: &str, reference: &str) -> Result<String, &'static str> {
    const UNREAD: &str = "a URI not read here";
    let (path, fragment) = match reference.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (reference, None),
    };
    if fragment.is_some_and(|fragment| !plain_fragment(fragment)) {
        return Err(UNREAD);
    }
    let with_fragment = |resolved: &str| match fragment {
        Some(fragment) => format!("{resolved}#{fragment}"),
        None => resolved.to_owned(),
    };
    if path.contains(':') {
        return if absolute(path).is_some() {
            Ok(with_fragment(path))
        } else {
            Err(UNREAD)
        };
    }
    let base = without_fragment(base);
    if !base.is_empty() && absolute(base).is_none() {
        return Err(UNREAD);
    }
    if path.is_empty() {
        return Ok(with_fragment(base));
    }
    if path.starts_with("//") || !plain_segments(path.trim_start_matches('/')) {
        return Err(UNREAD);
    }
    if base.is_empty() {
        return Ok(with_fragment(path));
    }
    let origin = absolute(base).unwrap_or_default();
    let merged = if path.starts_with('/') {
        format!("{}{path}", &base[..origin])
    } else {
        let directory = &base[..=base.rfind('/').unwrap_or(origin)];
        format!("{directory}{path}")
    };
    Ok(with_fragment(&merged))
}

/// `resolveUrl`: the reference normalised, then resolved.
fn resolve_url(base: &str, reference: &str) -> Result<String, &'static str> {
    uri_resolve(base, normalize_id(reference))
}

/// `ANCHOR`.
fn anchor_ok(anchor: &str) -> bool {
    let mut chars = anchor.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
}

/// What `getSchemaRefs` threw, and where ajv's words are not read here.
fn ambiguous(reference: &str) -> Compiled {
    Compiled::Throws(format!(
        "reference \"{reference}\" resolves to more than one schema"
    ))
}

/// `getSchemaRefs`' walk, with its state.
struct Collect<'a> {
    path_prefix: String,
    base_ids: HashMap<String, String>,
    schema_refs: HashSet<String>,
    refs: HashMap<String, Target>,
    local: HashMap<String, &'a Value>,
}

impl<'a> Collect<'a> {
    /// `_traverse` with `allKeys: true`, calling `pre` for each object but the root.
    fn traverse(
        &mut self,
        schema: &'a Value,
        pointer: &str,
        parent: Option<&str>,
        depth: usize,
    ) -> Result<(), Compiled> {
        let Value::Object(fields) = schema else {
            return Ok(());
        };
        if depth > 512 {
            return Err(Compiled::Unknown("a document too deep to walk"));
        }
        if let Some(parent) = parent {
            self.pre(schema, fields, pointer, parent)?;
        }
        for key in super::js_keys(fields) {
            if key == "__proto__" {
                return Err(Compiled::Unknown("a key named __proto__"));
            }
            let child = &fields[key];
            if let Value::Array(items) = child {
                if ARRAY_KEYWORDS.contains(&key) {
                    for (index, item) in items.iter().enumerate() {
                        self.traverse(
                            item,
                            &format!("{pointer}/{key}/{index}"),
                            Some(pointer),
                            depth + 1,
                        )?;
                    }
                }
            } else if PROPS_KEYWORDS.contains(&key) {
                if let Value::Object(map) = child {
                    for name in super::js_keys(map) {
                        if name == "__proto__" {
                            return Err(Compiled::Unknown("a key named __proto__"));
                        }
                        let escaped = name.replace('~', "~0").replace('/', "~1");
                        self.traverse(
                            &map[name],
                            &format!("{pointer}/{key}/{escaped}"),
                            Some(pointer),
                            depth + 1,
                        )?;
                    }
                }
            } else if !SKIP_KEYWORDS.contains(&key) {
                self.traverse(child, &format!("{pointer}/{key}"), Some(pointer), depth + 1)?;
            }
        }
        Ok(())
    }

    fn pre(
        &mut self,
        schema: &'a Value,
        fields: &Map<String, Value>,
        pointer: &str,
        parent: &str,
    ) -> Result<(), Compiled> {
        let full_path = format!("{}{pointer}", self.path_prefix);
        let mut inner = self.base_ids.get(parent).cloned().unwrap_or_default();
        if let Some(Value::String(id)) = fields.get("$id") {
            inner = self.add_ref(id, &inner, schema, &full_path)?;
        }
        for name in ["$anchor", "$dynamicAnchor"] {
            if let Some(Value::String(anchor)) = fields.get(name) {
                if !anchor_ok(anchor) {
                    return Err(Compiled::Throws(format!("invalid anchor \"{anchor}\"")));
                }
                self.add_ref(&format!("#{anchor}"), &inner, schema, &full_path)?;
            }
        }
        self.base_ids.insert(pointer.to_owned(), inner);
        Ok(())
    }

    fn add_ref(
        &mut self,
        reference: &str,
        inner: &str,
        schema: &'a Value,
        full_path: &str,
    ) -> Result<String, Compiled> {
        let resolved = if inner.is_empty() {
            reference.to_owned()
        } else {
            uri_resolve(inner, reference).map_err(Compiled::Unknown)?
        };
        let resolved = normalize_id(&resolved).to_owned();
        if resolved.contains("json-schema.org") {
            return Err(Compiled::Unknown("an id among the meta-schemas'"));
        }
        if !self.schema_refs.insert(resolved.clone()) {
            return Err(ambiguous(&resolved));
        }
        if resolved != normalize_id(full_path) {
            if resolved.starts_with('#') {
                if self
                    .local
                    .get(resolved.as_str())
                    .is_some_and(|held| !super::js_equal(held, schema))
                {
                    return Err(ambiguous(&resolved));
                }
                self.local.insert(resolved.clone(), schema);
            } else {
                self.refs
                    .insert(resolved.clone(), Target::Path(full_path.to_owned()));
            }
        }
        Ok(resolved)
    }
}

impl<'a> Registry<'a> {
    /// `_addSchema(document)`: its ids and anchors registered, or what ajv throws doing so.
    pub(super) fn build(document: &'a Value, dialect: Dialect) -> Result<Self, Compiled> {
        let id = match document.get("$id") {
            Some(Value::String(id)) => id.as_str(),
            Some(other) if truthy(other) => {
                return Err(Compiled::Unknown("an $id that is not a string"));
            }
            _ => "",
        };
        let root_base = normalize_id(id).to_owned();
        let root_address = without_fragment(&root_base);
        if !root_address.is_empty() && absolute(root_address).is_none() {
            return Err(Compiled::Unknown("an $id not read here"));
        }
        let mut collect = Collect {
            path_prefix: format!("{root_address}#"),
            base_ids: HashMap::from([(String::new(), root_base.clone())]),
            schema_refs: HashSet::new(),
            refs: HashMap::new(),
            local: HashMap::new(),
        };
        collect.traverse(document, "", None, 0)?;
        let mut refs = collect.refs;
        if !root_base.starts_with('#') {
            if !root_base.is_empty() && refs.contains_key(&root_base) {
                return Err(Compiled::Throws(format!(
                    "schema with key or id \"{root_base}\" already exists"
                )));
            }
            refs.insert(root_base.clone(), Target::Root);
        }
        let registry = Self {
            root: document,
            root_base,
            refs,
            local: collect.local,
            dialect,
            bases: RefCell::new(Vec::new()),
        };
        let top = registry.shown(&registry.root_base).to_owned();
        registry.intern(top, Some(std::ptr::from_ref(document)));
        Ok(registry)
    }

    /// `it.baseId` for a schema compiled with `base`: `compileSchema`'s `sch.baseId || rootId`.
    fn shown(&self, base: &str) -> String {
        if base.is_empty() {
            format!("{}#", without_fragment(&self.root_base))
        } else {
            base.to_owned()
        }
    }

    fn intern(&self, base: String, top: Option<*const Value>) -> usize {
        let mut bases = self.bases.borrow_mut();
        if let Some(found) = bases.iter().position(|(b, t)| *b == base && *t == top) {
            return found;
        }
        bases.push((base, top));
        bases.len() - 1
    }

    /// The base a schema reached with `doc` is compiled with (`it.baseId`).
    pub(super) fn base(&self, doc: usize) -> String {
        self.bases.borrow()[doc].0.clone()
    }

    /// `updateContext` on entering `schema` (`subSchemaObjCode`), which a compiled reference's
    /// own top does not run (`topSchemaObjCode`).
    pub(super) fn enter(&self, doc: usize, schema: &Value) -> Result<usize, &'static str> {
        let (base, top) = self.bases.borrow()[doc].clone();
        if top == Some(std::ptr::from_ref(schema)) {
            return Ok(self.intern(base, None));
        }
        match schema.get("$id") {
            Some(Value::String(id)) if !id.is_empty() => {
                Ok(self.intern(resolve_url(&base, id)?, None))
            }
            Some(other) if truthy(other) => Err("an $id that is not a string"),
            _ if top.is_some() => Ok(self.intern(base, None)),
            _ => Ok(doc),
        }
    }

    /// `resolveRef(root, it.baseId, $ref)`: the schema a `$ref` in a schema compiled with `doc`
    /// names, and the `doc` it is compiled with.
    pub(super) fn reference(
        &self,
        doc: usize,
        reference: &str,
    ) -> Result<Option<(usize, &'a Value)>, &'static str> {
        let base = self.base(doc);
        let resolved = resolve_url(&base, reference)?;
        let found = match self.resolve(&resolved)? {
            Some(found) => Some(found),
            None => self
                .local
                .get(resolved.as_str())
                .map(|schema| (*schema, base.clone())),
        };
        Ok(match found {
            Some((schema, base)) => {
                if !schema.is_object() && !schema.is_boolean() {
                    return Err("a $ref to something that is not a schema");
                }
                let shown = self.shown(&base);
                Some((self.intern(shown, Some(std::ptr::from_ref(schema))), schema))
            }
            None => None,
        })
    }

    /// `resolve`: through `this.refs`, else `resolveSchema`.
    fn resolve(&self, reference: &str) -> Resolved<'a> {
        let mut reference = reference.to_owned();
        for _ in 0..64 {
            match self.refs.get(&reference) {
                Some(Target::Path(path)) => reference = path.clone(),
                Some(Target::Root) => return Ok(Some((self.root, self.root_base.clone()))),
                None => {
                    if reference.contains("json-schema.org") {
                        return Err("a reference to a meta-schema");
                    }
                    return self.resolve_schema(&reference, 0);
                }
            }
        }
        Err("references that name each other")
    }

    /// `resolveSchema`.
    fn resolve_schema(&self, reference: &str, depth: usize) -> Resolved<'a> {
        if depth > 64 {
            return Err("references that resolve through each other");
        }
        let (address, fragment) = match reference.split_once('#') {
            Some((address, fragment)) => (address, Some(fragment)),
            None => (reference, None),
        };
        let root_full = format!("{}#", without_fragment(&self.root_base));
        let keys = self
            .root
            .as_object()
            .is_some_and(|fields| !fields.is_empty());
        if keys && format!("{address}#") == root_full {
            return self.pointer(fragment, self.root, self.root_base.clone(), depth);
        }
        match self.refs.get(address) {
            Some(Target::Path(path)) => match self.resolve_schema(path, depth + 1)? {
                Some((schema, base)) if schema.is_object() => {
                    self.pointer(fragment, schema, base, depth)
                }
                _ => Ok(None),
            },
            Some(Target::Root) => {
                if address == normalize_id(reference) {
                    let base = match self.root.get("$id") {
                        Some(Value::String(id)) if !id.is_empty() => resolve_url(&root_full, id)?,
                        _ => root_full,
                    };
                    Ok(Some((self.root, base)))
                } else {
                    self.pointer(fragment, self.root, self.root_base.clone(), depth)
                }
            }
            None if address.contains("json-schema.org") => Err("a reference to a meta-schema"),
            None => Ok(None),
        }
    }

    /// `getJsonPointer`.
    fn pointer(
        &self,
        fragment: Option<&str>,
        mut schema: &'a Value,
        mut base: String,
        depth: usize,
    ) -> Resolved<'a> {
        let Some(pointer) = fragment.and_then(|fragment| fragment.strip_prefix('/')) else {
            return Ok(None);
        };
        for part in pointer.split('/') {
            if part.contains('%') {
                return Err("a pointer with an escape");
            }
            let key = part.replace("~1", "/").replace("~0", "~");
            schema = match schema {
                Value::Bool(_) => return Ok(None),
                Value::Object(fields) => match fields.get(&key) {
                    Some(next) => next,
                    None if OBJECT_PROTOTYPE.contains(&key.as_str()) => {
                        return Err("a pointer through Object.prototype");
                    }
                    None => return Ok(None),
                },
                Value::Array(items) => {
                    match key.parse::<usize>().ok().filter(|n| n.to_string() == key) {
                        Some(index) => match items.get(index) {
                            Some(next) => next,
                            None => return Ok(None),
                        },
                        None => return Err("a pointer through a list's properties"),
                    }
                }
                _ => return Err("a pointer through a value that is not a schema"),
            };
            if !PREVENT_SCOPE_CHANGE.contains(&part)
                && let Some(id) = schema.get("$id").filter(|id| truthy(id))
            {
                let Value::String(id) = id else {
                    return Err("an $id that is not a string");
                };
                base = resolve_url(&base, id)?;
            }
        }
        let mut found = None;
        if let Value::Object(fields) = schema
            && let Some(reference) = fields.get("$ref").filter(|r| truthy(r))
            && !has_rules_but_ref(self.dialect, fields)
        {
            let Value::String(reference) = reference else {
                return Err("a $ref that is not a string");
            };
            let resolved = resolve_url(&base, reference)?;
            found = self.resolve_schema(&resolved, depth + 1)?;
        }
        let (schema, base) = found.unwrap_or((schema, base));
        Ok((!std::ptr::eq(schema, self.root)).then_some((schema, base)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_resolves_as_fast_uri_resolves_it_where_the_two_cannot_differ() {
        let cases = [
            ("#", "#", "#"),
            ("#", "", ""),
            ("", "#/a", "#/a"),
            ("#", "https://y.org/b.json", "https://y.org/b.json"),
            ("#", "b.json", "b.json"),
            ("https://x.org/a/r.json", "", "https://x.org/a/r.json"),
            ("https://x.org/a/r.json", "b.json", "https://x.org/a/b.json"),
            (
                "https://x.org/a/r.json",
                "sub/b.json",
                "https://x.org/a/sub/b.json",
            ),
            (
                "https://x.org/a/sub/b.json",
                "sub/b.json",
                "https://x.org/a/sub/sub/b.json",
            ),
            ("https://x.org/a/r.json", "/c.json", "https://x.org/c.json"),
            ("https://x.org/A/r", "b", "https://x.org/A/b"),
            (
                "https://x.org/a/r.json#foo",
                "#/a",
                "https://x.org/a/r.json#/a",
            ),
            ("https://x.org/a/r.json#foo", "", "https://x.org/a/r.json"),
            (
                "https://x.org/a/r.json",
                "b.json#foo",
                "https://x.org/a/b.json#foo",
            ),
            ("https://x.org/a/", "b.json", "https://x.org/a/b.json"),
            (
                "https://x.org/a/r.json",
                "#/$defs/~1x",
                "https://x.org/a/r.json#/$defs/~1x",
            ),
        ];
        for (base, reference, expected) in cases {
            assert_eq!(
                uri_resolve(base, reference).as_deref(),
                Ok(expected),
                "{base} | {reference}"
            );
        }
        for (base, reference) in [
            ("https://x.org/a/r.json", "../c.json"),
            ("https://x.org/a/r.json", "#/$defs/a b"),
            ("https://x.org/a/r.json", "#/$defs/%24a"),
            ("https://X.org/a", "b"),
            ("https://x.org", "b.json"),
            ("urn:x:y", "#foo"),
            ("r.json", "b.json"),
        ] {
            assert!(
                uri_resolve(base, reference).is_err(),
                "{base} | {reference}"
            );
        }
    }

    #[test]
    fn an_anchor_is_a_letter_or_underscore_then_plain_characters() {
        assert!(anchor_ok("foo") && anchor_ok("_a-1.b") && anchor_ok("Foo"));
        assert!(!anchor_ok("1foo") && !anchor_ok("") && !anchor_ok("a b") && !anchor_ok("a/b"));
    }
}
