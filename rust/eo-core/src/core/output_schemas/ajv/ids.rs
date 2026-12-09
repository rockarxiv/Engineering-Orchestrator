//! `$id` and `$anchor`, as `ajv@8.20.0` registers and resolves them: `getSchemaRefs` and
//! `_addSchema` (`lib/compile/resolve.ts`, `lib/core.ts`) when the document is added, and
//! `resolveRef`, `resolve`, `resolveSchema` and `getJsonPointer` (`lib/compile/index.ts`) when a
//! `$ref` is compiled. Each is read here as ajv writes it, quirks included: `prefixItems` is not
//! walked for ids (`json-schema-traverse` does not know it), an anchor is registered in every
//! dialect, a pointer through `properties` or `definitions` keeps its base, a reference through a
//! nested document's root that is itself only a `$ref` recurses until JavaScript's stack runs out,
//! and a schema reached through an anchor of a document with no `$id` keeps the referrer's base.
//!
//! A URI is read as ajv reads it, through `fast-uri` ([`fast_uri`], its port): `getFullPath`
//! serialises it parsed and keeps what is before the fragment, `resolveUrl` resolves it, and what
//! `fast-uri` throws, ajv throws.
//!
//! The meta-schemas the instance registered are in `this.refs` too: an id naming one is
//! ambiguous unless its schema is that meta-schema, a root id naming one is taken
//! (`_checkUnique`), and a reference to one is answered [`META_REFERENCE`], for the judge to
//! call the meta-schema's function where it names a document whole, or to hand back where it
//! points into one.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::{Compiled, Dialect, OBJECT_PROTOTYPE, has_rules_but_ref};
use crate::ported::fast_uri;

/// `this.refs[...]`: the document itself, or where in it (`#/…`) an id or anchor points.
enum Target {
    Root,
    Path(String),
}

/// What resolving a URI comes to: a schema and the base it is compiled with, nothing, or what
/// stops the compile ([`Compiled::Throws`] or [`Compiled::Unknown`]).
pub(super) type Resolved<'a> = Result<Option<(&'a Value, String)>, Compiled>;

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

/// Whether the document names an `$id`, an `$anchor` or a `$dynamicAnchor` (registered as an
/// anchor too) anywhere, or a `$ref` that is not a
/// pointer of plain characters into it: the documents read through a [`Registry`] rather than as
/// one resource with no base.
/// What [`Registry::reference`] answers for a reference into `json-schema.org`, which names
/// nothing in the document: [`Registry::resolved`] says which URI it named.
pub(super) const META_REFERENCE: &str = "a reference to a meta-schema";

pub(super) fn needed(value: &Value) -> bool {
    let plain = |reference: &str| {
        reference.strip_prefix('#').is_some_and(|pointer| {
            (pointer.is_empty() || pointer.starts_with('/'))
                && pointer
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.~$/-".contains(c))
        })
    };
    match value {
        Value::Object(fields) => fields.iter().any(|(key, child)| {
            key == "$id"
                || key == "$anchor"
                || key == "$dynamicAnchor"
                || (key == "$ref" && child.as_str().is_some_and(|reference| !plain(reference)))
                || needed(child)
        }),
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
    /// `getFullPath(root.baseId)`.
    root_full: String,
    refs: HashMap<String, Target>,
    local: HashMap<String, &'a Value>,
    dialect: Dialect,
    /// Each base a schema is compiled with, and the schema (if any) that base was resolved for,
    /// whose own `$id` it already holds (a compiled reference's top, which ajv does not update).
    bases: RefCell<Vec<(String, Option<*const Value>)>>,
}

/// JavaScript's truthiness, for `schema.$id`, `schema.$ref` and `schema.$async`.
pub(super) fn truthy(value: &Value) -> bool {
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

/// `getFullPath(resolver, id)` (`_getFullPath` of the parsed id): the id serialised, up to its
/// fragment, and `#`.
fn full_path(id: &str) -> Result<String, Compiled> {
    let serialized = fast_uri::parse_serialize(id).map_err(Compiled::Throws)?;
    Ok(format!(
        "{}#",
        serialized.split('#').next().unwrap_or_default()
    ))
}

/// `resolveUrl`: the reference normalised, then resolved.
fn resolve_url(base: &str, reference: &str) -> Result<String, Compiled> {
    fast_uri::resolve(base, normalize_id(reference)).map_err(Compiled::Throws)
}

/// `decodeURIComponent`: each escape decoded as UTF-8, or the `URIError` it throws.
fn decode_uri_component(text: &str) -> Result<String, Compiled> {
    let malformed = || Compiled::Throws("URI malformed".into());
    if !text.contains('%') {
        return Ok(text.to_owned());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = bytes
                .get(at + 1..at + 3)
                .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
                .ok_or_else(malformed)?;
            let pair = std::str::from_utf8(pair).map_err(|_| malformed())?;
            out.push(u8::from_str_radix(pair, 16).map_err(|_| malformed())?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| malformed())
}

/// The fragment `fast-uri` parses out of a URI (`parse(ref).fragment`).
fn fragment(uri: &str) -> Option<String> {
    fast_uri::parse_fragment(uri)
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
    dialect: Dialect,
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
            fast_uri::resolve(inner, reference).map_err(Compiled::Throws)?
        };
        let resolved = normalize_id(&resolved).to_owned();
        if !self.schema_refs.insert(resolved.clone()) {
            return Err(ambiguous(&resolved));
        }
        // `this.refs` holds the meta-schemas the instance registered, and the name it gives the
        // first: an id naming one is ambiguous unless the schema is that meta-schema.
        if let super::MetaTarget::Document(index) = super::meta_target(self.dialect, &resolved) {
            let (_, meta) = &super::meta_documents(self.dialect)[index];
            if !super::js_equal(meta, schema) {
                return Err(ambiguous(&resolved));
            }
            return Ok(resolved);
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
        let root_full = full_path(&root_base)?;
        let mut collect = Collect {
            dialect,
            path_prefix: root_full.clone(),
            base_ids: HashMap::from([(String::new(), root_base.clone())]),
            schema_refs: HashSet::new(),
            refs: HashMap::new(),
            local: HashMap::new(),
        };
        collect.traverse(document, "", None, 0)?;
        let mut refs = collect.refs;
        if !root_base.starts_with('#') {
            // `_checkUnique`: the meta-schemas the instance registered (and the name it gives
            // the first) are taken.
            let registered = matches!(
                super::meta_target(dialect, &root_base),
                super::MetaTarget::Document(_)
            );
            if !root_base.is_empty() && (registered || refs.contains_key(&root_base)) {
                return Err(Compiled::Throws(format!(
                    "schema with key or id \"{root_base}\" already exists"
                )));
            }
            refs.insert(root_base.clone(), Target::Root);
        }
        let registry = Self {
            root: document,
            root_base,
            root_full,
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
            self.root_full.clone()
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
    pub(super) fn enter(&self, doc: usize, schema: &Value) -> Result<usize, Compiled> {
        let (base, top) = self.bases.borrow()[doc].clone();
        if top == Some(std::ptr::from_ref(schema)) {
            return Ok(self.intern(base, None));
        }
        match schema.get("$id") {
            Some(Value::String(id)) if !id.is_empty() => {
                Ok(self.intern(resolve_url(&base, id)?, None))
            }
            Some(other) if truthy(other) => Err(Compiled::Unknown("an $id that is not a string")),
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
    ) -> Result<Option<(usize, &'a Value)>, Compiled> {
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
                    return Err(Compiled::Unknown(
                        "a $ref to something that is not a schema",
                    ));
                }
                let shown = self.shown(&base);
                Some((self.intern(shown, Some(std::ptr::from_ref(schema))), schema))
            }
            None => None,
        })
    }

    /// The URI a reference from `doc` names (`resolveUrl`).
    pub(super) fn resolved(&self, doc: usize, reference: &str) -> Result<String, Compiled> {
        resolve_url(&self.base(doc), reference)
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
                        return Err(Compiled::Unknown(META_REFERENCE));
                    }
                    return self.resolve_schema(&reference, 0);
                }
            }
        }
        Err(Compiled::Unknown("references that name each other"))
    }

    /// `resolveSchema`.
    fn resolve_schema(&self, reference: &str, depth: usize) -> Resolved<'a> {
        if depth > 64 {
            return Err(Compiled::Unknown(
                "references that resolve through each other",
            ));
        }
        let fragment = fragment(reference);
        let ref_path = full_path(reference)?;
        let keys = self
            .root
            .as_object()
            .is_some_and(|fields| !fields.is_empty());
        if keys && ref_path == self.root_full {
            return self.pointer(
                fragment.as_deref(),
                self.root,
                self.root_base.clone(),
                depth,
            );
        }
        let address = normalize_id(&ref_path);
        match self.refs.get(address) {
            Some(Target::Path(path)) => match self.resolve_schema(path, depth + 1)? {
                Some((schema, base)) if schema.is_object() => {
                    self.pointer(fragment.as_deref(), schema, base, depth)
                }
                _ => Ok(None),
            },
            Some(Target::Root) => {
                if address == normalize_id(reference) {
                    let base = match self.root.get("$id") {
                        Some(Value::String(id)) if !id.is_empty() => {
                            resolve_url(&self.root_full, id)?
                        }
                        _ => self.root_full.clone(),
                    };
                    Ok(Some((self.root, base)))
                } else {
                    self.pointer(
                        fragment.as_deref(),
                        self.root,
                        self.root_base.clone(),
                        depth,
                    )
                }
            }
            None if address.contains("json-schema.org") => Err(Compiled::Unknown(META_REFERENCE)),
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
            let key = decode_uri_component(part)?
                .replace("~1", "/")
                .replace("~0", "~");
            schema = match schema {
                Value::Bool(_) => return Ok(None),
                Value::Object(fields) => match fields.get(&key) {
                    Some(next) => next,
                    None if OBJECT_PROTOTYPE.contains(&key.as_str()) => {
                        return Err(Compiled::Unknown("a pointer through Object.prototype"));
                    }
                    None => return Ok(None),
                },
                Value::Array(items) => {
                    match key.parse::<usize>().ok().filter(|n| n.to_string() == key) {
                        Some(index) => match items.get(index) {
                            Some(next) => next,
                            None => return Ok(None),
                        },
                        None => {
                            return Err(Compiled::Unknown("a pointer through a list's properties"));
                        }
                    }
                }
                _ => {
                    return Err(Compiled::Unknown(
                        "a pointer through a value that is not a schema",
                    ));
                }
            };
            if !PREVENT_SCOPE_CHANGE.contains(&part)
                && let Some(id) = schema.get("$id").filter(|id| truthy(id))
            {
                let Value::String(id) = id else {
                    return Err(Compiled::Unknown("an $id that is not a string"));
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
                return Err(Compiled::Unknown("a $ref that is not a string"));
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
    fn a_uri_resolves_and_is_cut_to_its_full_path_as_ajv_does() {
        assert_eq!(resolve_url("", "#/a").ok(), Some("#/a".into()));
        assert_eq!(
            resolve_url("https://x.org/a/r.json", "../c.json#").ok(),
            Some("https://x.org/c.json".into())
        );
        assert_eq!(
            full_path("HTTP://X.org:80/a?q#f").ok(),
            Some("http://x.org/a?q#".into())
        );
        assert_eq!(full_path("").ok(), Some("#".into()));
        assert!(
            matches!(full_path("1a:b"), Err(Compiled::Throws(message)) if message == "URI scheme is malformed.")
        );
        assert_eq!(fragment("#/$defs/a%20b").as_deref(), Some("/$defs/a%20b"));
        assert_eq!(fragment("urn:x:y"), None);
        assert_eq!(
            decode_uri_component("%24defs%C3%BC").ok(),
            Some("$defs\u{fc}".into())
        );
        assert!(
            matches!(decode_uri_component("%FF"), Err(Compiled::Throws(message)) if message == "URI malformed")
        );
        assert!(decode_uri_component("%2").is_err() && decode_uri_component("%+1").is_err());
    }

    #[test]
    fn an_anchor_is_a_letter_or_underscore_then_plain_characters() {
        assert!(anchor_ok("foo") && anchor_ok("_a-1.b") && anchor_ok("Foo"));
        assert!(!anchor_ok("1foo") && !anchor_ok("") && !anchor_ok("a b") && !anchor_ok("a/b"));
    }
}
