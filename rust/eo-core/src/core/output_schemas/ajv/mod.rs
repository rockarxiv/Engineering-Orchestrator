//! The core's JSON Schema judge: a document read as `jsonSchemaOutputSchema` reads it — `ajv@8.20.0`'s
//! `Ajv2020`, `Ajv2019` or draft-07 `Ajv`, whichever its `$schema` names, with `allErrors: true,
//! strict: false` and no formats (`packages/core/src/schemas/outputSchema.ts`) — whether it
//! compiles, in ajv's own words where it does not, and what it says of a value, in ajv's order and
//! words (W8 LD-3).
//!
//! **One judge.** Every place the core asks what ajv would — an action definition's fields on a
//! save (`fieldProblems`), the answer document a definition makes (`compiledSchemaFor`), a pack's
//! or a document's carried schema (`unreadableSchema`), a composed decomposition and a result held
//! to any of them — asks [`compile`] and [`parse`] here, so the core holds one reading of JSON
//! Schema, as the TypeScript holds one ajv.
//!
//! **Compiling** is what ajv does in `compile`: the dialect `validatorFor` reads (an edition EO
//! does not read refused in EO's words), the document checked against that dialect's meta-schema —
//! the meta-schema itself, as ajv bundles it (`meta/`, `meta-2019-09/`, `meta-draft-07.json`), read
//! by this same judge, so a document that is not JSON Schema is refused with ajv's `schema is
//! invalid: data/… …` sentence — and then what
//! ajv's code generation throws: `nullable` without `type`, the retired `id`, an empty `enum`, a
//! `$ref` that names nothing.
//!
//! **Validating** follows ajv's generated code: a type it cannot leave to a group first; then the
//! keywords for any value (`$ref`, `const`, `enum`, `not`, `anyOf`, `oneOf`, `allOf`, `if`), and
//! each type's group in turn (a number's, a string's, an array's, an object's), each only on a
//! value of that type, a single `type` whose group the document uses reported in that group's
//! place; `anyOf` and `oneOf` dropping their branches' errors when they pass, `not` and `if`
//! keeping none of their own. The dialects differ only in which keywords have code: draft-07 and
//! 2019-09 spell a tuple as `items` with `additionalItems` past it where 2020-12 has `prefixItems`
//! and `items`, and draft-07 has no `minContains`, `maxContains`, `dependentRequired`,
//! `dependentSchemas` or dynamic references ([`Dialect`]). A dynamic reference runs as ajv's
//! generated code runs it, not as the specification resolves it ([`dynamic`]). Object keys are read in JavaScript's
//! order. A string's length is
//! its code points (`ucs2length`). A `pattern` is a JavaScript regular expression with `u`, read
//! through [`pattern`]: run by `regex` where the two mean the same, else by [`js_regex`]'s
//! backtracking matcher (a lookaround, a back-reference, `\B`). A test that matcher does not
//! settle within its limits leaves that value's reading to the backend ([`parse`]).
//!
//! **What is not read here** is [`Compiled::Unknown`], and whoever asked leaves the call to the
//! backend as before: a reference into the meta-schemas ajv registers ([`ids`] reads every other
//! `$id` and `$ref`, through `fast-uri`'s port), a `$dynamicRef` or `$recursiveRef` whose anchor is set somewhere other
//! than the root or beside an embedded `$id` ([`dynamic`] reads the rest), what ajv tracks of the evaluated
//! properties and items where [`evaluated`] does not follow it (beside a reference ajv compiles
//! into a function of its own, inside an `if`, or where ajv's validator throws), a
//! `pattern` with a property escape or that JavaScript refuses (V8's sentence), and references
//! that return to the same value beside what may stop ajv reading further. A property named after
//! one of `Object.prototype`'s methods is read as ajv reads it: on an object without it, the
//! method ([`INHERITED`]).

mod dynamic;
mod evaluated;
mod ids;
mod js_regex;
pub mod pattern;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::{Issue, js_equal, js_keys, js_number};

/// The dialect a document with none is read in, and the one read here.
pub const DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// `DIALECTS`' keys, in the order `validatorFor`'s refusal lists them.
const SUPPORTED: [&str; 3] = [
    "https://json-schema.org/draft/2020-12/schema",
    "https://json-schema.org/draft/2019-09/schema",
    "http://json-schema.org/draft-07/schema",
];

/// What `jsonSchemaOutputSchema(document)` comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compiled {
    /// It compiles: [`parse`] reads values against it.
    Compiles,
    /// It throws, with this `error.message`.
    Throws(String),
    /// What it comes to turns on something not read here (named): the backend's to answer.
    Unknown(&'static str),
}

/// Whether the document compiles and every keyword it uses is read here.
pub fn vouches(document: &Value) -> bool {
    compile(document) == Compiled::Compiles
}

/// `jsonSchemaOutputSchema(document)`: whether it compiles, and ajv's message where it throws.
pub fn compile(document: &Value) -> Compiled {
    judge_compile(document, false)
}

/// Whether `ajv.compile(document)` throws, and nothing more: the question `compiledSchemaFor`,
/// `fieldProblems` and the registry's listing ask (W8 LF-1). It answers where [`compile`] cannot
/// only because reading a *value* against the document turns on what is not read here, and
/// compiling does not: the evaluated properties and items where [`evaluated`] does not follow
/// ajv's tracking of them, references that return
/// to the same value (which overflow JavaScript's stack when a value is read, not when the
/// document is compiled), and a `pattern` JavaScript compiles that neither `regex` nor
/// [`js_regex`] runs (a property escape: [`pattern::compiles`]). A [`Compiled::Compiles`] here is
/// no licence to [`parse`]: that still asks [`vouches`].
pub fn compiles(document: &Value) -> Compiled {
    judge_compile(document, true)
}

fn judge_compile(document: &Value, compiling_only: bool) -> Compiled {
    // `validatorFor(document)`: a `$schema` that is not a string is no declaration at all.
    let declared = match document.get("$schema") {
        Some(Value::String(dialect)) => dialect.as_str(),
        _ => DIALECT,
    };
    let edition = declared.strip_suffix('#').unwrap_or(declared);
    let Some(dialect) = Dialect::of(edition) else {
        return Compiled::Throws(format!(
            "This JSON Schema document declares the dialect \"{declared}\", which EO cannot read. Supported: {}.",
            SUPPORTED.join(", ")
        ));
    };
    let keywords = match document {
        Value::Bool(_) => return Compiled::Compiles,
        Value::Object(keywords) => keywords,
        // `dialectOf(null)` reads `null["$schema"]`.
        Value::Null => {
            return Compiled::Throws("Cannot read properties of null (reading '$schema')".into());
        }
        // A list is an object to `typeof`: the meta-schema refuses it.
        Value::Array(_) => {
            return Compiled::Throws(format!(
                "schema is invalid: {}",
                errors_text(&Scope::meta(dialect).judge(document))
            ));
        }
        _ => return Compiled::Throws("schema must be object or boolean".into()),
    };
    // `_addSchema`: the ids and anchors registered (`getSchemaRefs`) before the meta-schema is
    // asked, so what that throws comes first.
    let ids = if ids::needed(document) {
        match ids::Registry::build(document, dialect) {
            Ok(registry) => Some(registry),
            Err(stop) => return stop,
        }
    } else {
        None
    };
    // `validateSchema`.
    if keywords
        .get("$schema")
        .is_some_and(|dialect| !dialect.is_string())
    {
        return Compiled::Throws("$schema must be a string".into());
    }
    let faults = Scope::meta(dialect).judge(document);
    if !faults.is_empty() {
        return Compiled::Throws(format!("schema is invalid: {}", errors_text(&faults)));
    }
    if let Some(reason) = dynamic::unread(dialect, document, compiling_only) {
        return Compiled::Unknown(reason);
    }
    let scope = Scope::new(vec![("", document)], dialect, ids);
    let mut walk = Walk::new(&scope, document, compiling_only);
    if let Err(stop) = walk.schema(0, document) {
        return stop;
    }
    if !compiling_only && walk.marked.is_none() {
        return Compiled::Unknown("a dynamic reference compiled both before and after its anchor");
    }
    walk.tie_loose();
    // A reference that comes back to the same value overflows ajv's stack when a value reaches
    // it, which [`parse`] reads; beside `unevaluated*`, whose tracking runs its context's
    // schemas again here, it is not followed.
    // So is one where ajv's `anyOf` may stop at a passing branch ([`dynamic::any_of_may_stop`]),
    // since a branch after it may be the one that comes back.
    if !compiling_only
        && walk.returns_to_itself()
        && (mentions_unevaluated(document)
            || (dialect != Dialect::Draft07 && dynamic::any_of_may_stop(document)))
    {
        return Compiled::Unknown(
            "a reference that returns to the same value, beside unevaluated keywords or an anyOf that may stop early",
        );
    }
    Compiled::Compiles
}

fn mentions_unevaluated(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, child)| {
            key == "unevaluatedProperties"
                || key == "unevaluatedItems"
                || mentions_unevaluated(child)
        }),
        Value::Array(items) => items.iter().any(mentions_unevaluated),
        _ => false,
    }
}

/// What V8 throws when JavaScript's stack is full.
pub const STACK_OVERFLOW: &str = "Maximum call stack size exceeded";

/// `parse(data)`: `validate(data)` with `allErrors`, every error as `issueFromAjv` reads it (a
/// missing property at the property), or the message of what it throws: [`STACK_OVERFLOW`],
/// where a reference comes back to the same value (the same function, run on the same value,
/// with the same dynamic anchors set, calls itself again, and so on until the stack is full), or
/// V8's TypeError where `patternProperties` sets a key on the `props` variable a failed branch
/// left `undefined` ([`evaluated`]).
/// The document is one [`compile`] answers `Compiles` for. `Ok(None)` where a `pattern` run by
/// [`js_regex`] was not settled within its limits: the backend's to answer.
pub fn parse(document: &Value, data: &Value) -> Result<Option<Vec<Issue>>, String> {
    // An async validator's overflow rejects the promise `parse` reads as a pass.
    if asynchronous(document) {
        return Ok(Some(Vec::new()));
    }
    let scope = Scope::document(document);
    let faults = scope.judge(data);
    if scope.unsettled.get() {
        return Ok(None);
    }
    if let Some(thrown) = scope.thrown.take() {
        return Err(thrown);
    }
    Ok(Some(
        faults
            .into_iter()
            .map(|fault| {
                let mut path: Vec<Value> = fault.path.into_iter().map(Value::String).collect();
                if let Some(missing) = fault.missing {
                    path.push(Value::String(missing));
                }
                Issue {
                    path,
                    message: fault.message,
                }
            })
            .collect(),
    ))
}

/// The keywords ajv's `Ajv2020` gives code (`RULES.all`), in the order its code generation
/// reaches them: the group for any value, then a number's, a string's, an array's and an
/// object's, then the post group.
const UNTYPED: [&str; 18] = [
    "$dynamicAnchor",
    "$dynamicRef",
    "$recursiveAnchor",
    "$recursiveRef",
    "$comment",
    "id",
    "$ref",
    "type",
    "nullable",
    "const",
    "enum",
    "not",
    "anyOf",
    "oneOf",
    "allOf",
    "if",
    "then",
    "else",
];
const NUMBER: [&str; 6] = [
    "maximum",
    "minimum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "multipleOf",
    "format",
];
const STRING: [&str; 4] = ["maxLength", "minLength", "pattern", "format"];
const ARRAY: [&str; 9] = [
    "maxItems",
    "minItems",
    "prefixItems",
    "items",
    "contains",
    "uniqueItems",
    "maxContains",
    "minContains",
    "unevaluatedItems",
];
const OBJECT: [&str; 11] = [
    "maxProperties",
    "minProperties",
    "required",
    "propertyNames",
    "additionalProperties",
    "dependencies",
    "properties",
    "patternProperties",
    "dependentRequired",
    "dependentSchemas",
    "unevaluatedProperties",
];
/// `Ajv2019`'s array group: a tuple is `items` as a list, `additionalItems` past it.
const ARRAY_2019: [&str; 9] = [
    "maxItems",
    "minItems",
    "additionalItems",
    "items",
    "contains",
    "uniqueItems",
    "maxContains",
    "minContains",
    "unevaluatedItems",
];
/// Draft-07's `Ajv`: the same, without `maxContains` and `minContains`.
const ARRAY_07: [&str; 6] = [
    "maxItems",
    "minItems",
    "additionalItems",
    "items",
    "contains",
    "uniqueItems",
];

/// The edition a document is read in (`DIALECTS`): which ajv class `validatorFor` picks, and so
/// which keywords have code, which meta-schema judges the document, and how a tuple is spelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    /// `Ajv2020`.
    Draft2020,
    /// `Ajv2019`.
    Draft2019,
    /// `Ajv`, draft-07.
    Draft07,
}

impl Dialect {
    /// The dialect `edition` (a declared `$schema`, its empty fragment taken off) names.
    fn of(edition: &str) -> Option<Self> {
        match edition {
            DIALECT => Some(Self::Draft2020),
            "https://json-schema.org/draft/2019-09/schema" => Some(Self::Draft2019),
            "http://json-schema.org/draft-07/schema" => Some(Self::Draft07),
            _ => None,
        }
    }

    /// The dialect a document declares (`dialectOf`): 2020-12 where it declares none, or where
    /// its declaration is not one (which [`compile`] refuses first).
    fn declared(document: &Value) -> Self {
        match document.get("$schema") {
            Some(Value::String(declared)) => {
                Self::of(declared.strip_suffix('#').unwrap_or(declared)).unwrap_or(Self::Draft2020)
            }
            _ => Self::Draft2020,
        }
    }

    /// The keywords for any value: draft-07's `Ajv` has no dynamic or recursive references.
    fn untyped(self) -> &'static [&'static str] {
        match self {
            Self::Draft07 => &UNTYPED[4..],
            Self::Draft2020 | Self::Draft2019 => &UNTYPED,
        }
    }

    fn array(self) -> &'static [&'static str] {
        match self {
            Self::Draft2020 => &ARRAY,
            Self::Draft2019 => &ARRAY_2019,
            Self::Draft07 => &ARRAY_07,
        }
    }

    /// An object's: draft-07 has neither `dependentRequired` nor `dependentSchemas`, nor
    /// `unevaluatedProperties` (the unevaluated vocabulary's keywords close their type's group).
    fn object(self) -> &'static [&'static str] {
        match self {
            Self::Draft07 => &OBJECT[..8],
            Self::Draft2020 | Self::Draft2019 => &OBJECT,
        }
    }

    /// Whether `minContains` and `maxContains` are read (`opts.next`).
    fn counts_contains(self) -> bool {
        self != Self::Draft07
    }

    /// Whether a tuple is `items` as a list with `additionalItems` past it, rather than
    /// `prefixItems` with `items` past it.
    fn tuples_in_items(self) -> bool {
        self != Self::Draft2020
    }
}

/// The names every plain object inherits: `data[name] !== undefined` is true of them on any
/// object.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// What `data[name]` reads on an object without that property of its own, for each of
/// [`OBJECT_PROTOTYPE`]'s names: one of `Object.prototype`'s methods (`__proto__`, which
/// `allSchemaProperties` leaves out, is never read so). Each stands for its function by its
/// address ([`is_function`]): a value of no JSON type, equal to nothing.
static INHERITED: [Value; OBJECT_PROTOTYPE.len()] = [const { Value::Null }; OBJECT_PROTOTYPE.len()];

/// The method a plain object inherits under `name`, if it inherits one.
fn inherited(name: &str) -> Option<&'static Value> {
    OBJECT_PROTOTYPE
        .iter()
        .position(|held| *held == name && name != "__proto__")
        .map(|at| &INHERITED[at])
}

/// Whether `data` is one of [`INHERITED`]'s functions: `typeof` is `"function"`, so no type
/// holds of it, no group's keywords run on it, and `equal` finds it equal to no JSON value.
fn is_function(data: &Value) -> bool {
    INHERITED
        .iter()
        .any(|function| std::ptr::eq(function, data))
}

/// A `$ref` to a whole document on the web that is not one of the meta-schemas ajv registers
/// (`https://json-schema.org/…`): `http(s)://`, plain characters, no fragment. Nothing else is
/// registered under a URI, so ajv cannot resolve it.
fn elsewhere(reference: &str) -> bool {
    let lower = reference.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !lower.contains("json-schema.org")
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~/:".contains(c))
}

/// A number's bound: its keyword, how ajv says it, and when a value fails it.
type Limit = (&'static str, &'static str, fn(f64, f64) -> bool);

/// `RULES.all[keyword]`, in the dialect's ajv.
fn is_rule(dialect: Dialect, keyword: &str) -> bool {
    dialect.untyped().contains(&keyword)
        || NUMBER.contains(&keyword)
        || STRING.contains(&keyword)
        || dialect.array().contains(&keyword)
        || dialect.object().contains(&keyword)
}

/// `schemaHasRules`.
fn has_rules(dialect: Dialect, keywords: &Map<String, Value>) -> bool {
    keywords.keys().any(|keyword| is_rule(dialect, keyword))
}

/// `schemaHasRulesButRef`.
fn has_rules_but_ref(dialect: Dialect, keywords: &Map<String, Value>) -> bool {
    keywords
        .keys()
        .any(|keyword| keyword != "$ref" && is_rule(dialect, keyword))
}

/// `alwaysValidSchema`.
fn always_valid(dialect: Dialect, schema: &Value) -> bool {
    match schema {
        Value::Bool(value) => *value,
        Value::Object(keywords) => keywords.is_empty() || !has_rules(dialect, keywords),
        _ => false,
    }
}

/// `data[name] !== undefined` on an object.
fn present(object: &Map<String, Value>, name: &str) -> bool {
    object.contains_key(name) || OBJECT_PROTOTYPE.contains(&name)
}

/// `allSchemaProperties`: a map's keys in JavaScript's order, `__proto__` left out.
fn schema_properties(map: Option<&Value>) -> Vec<&str> {
    match map {
        Some(Value::Object(map)) => js_keys(map)
            .into_iter()
            .filter(|name| *name != "__proto__")
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether the document is an async one: its root's `$async` truthy, which makes ajv's
/// `validate` an `async` function. `parse` reads the promise it returns as a pass (`if
/// (validate(input))`), whatever the promise settles to, so every value passes such a document.
/// (One the document refuses leaves that promise rejected with nobody to catch it, which Node
/// then reports; nothing of that is answered here.)
///
/// Below the root, ajv compiles each function as async or not by its own top's `$async`, and
/// throws where a synchronous one holds an `$async` schema ("async schema in sync schema") or
/// calls an async one ("async schema referenced by sync schema"): [`Walk`] follows both. A
/// document that compiles with a synchronous root has no async function its values reach.
fn asynchronous(document: &Value) -> bool {
    document.get("$async").is_some_and(ids::truthy)
}

/// The types `type` names (`getJSONTypes`): one, a list, or none.
fn declared_types(keywords: &Map<String, Value>) -> Vec<&str> {
    match keywords.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// `checkDataType`.
fn is_type(kind: &str, data: &Value) -> bool {
    match kind {
        "string" => data.is_string(),
        "number" => data.is_number(),
        "integer" => data.as_f64().is_some_and(|number| number.fract() == 0.0),
        "boolean" => data.is_boolean(),
        "array" => data.is_array(),
        "object" => data.is_object(),
        "null" => data.is_null() && !is_function(data),
        _ => false,
    }
}

/// The groups ajv's rules fall in (`RULES.rules`), by the type each checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Number,
    String,
    Array,
    Object,
}

impl Group {
    const ALL: [Group; 4] = [Group::Number, Group::String, Group::Array, Group::Object];

    fn of(kind: &str) -> Option<Self> {
        match kind {
            "number" => Some(Self::Number),
            "string" => Some(Self::String),
            "array" => Some(Self::Array),
            "object" => Some(Self::Object),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::String => "string",
            Self::Array => "array",
            Self::Object => "object",
        }
    }

    fn keywords(self, dialect: Dialect) -> &'static [&'static str] {
        match self {
            Self::Number => &NUMBER,
            Self::String => &STRING,
            Self::Array => dialect.array(),
            Self::Object => dialect.object(),
        }
    }

    /// `shouldUseGroup`.
    fn used(self, dialect: Dialect, keywords: &Map<String, Value>) -> bool {
        self.keywords(dialect)
            .iter()
            .any(|k| keywords.contains_key(*k))
    }
}

/// One of ajv's errors: where (the instance path's segments), what, and a `required` error's
/// missing property, which `issueFromAjv` puts at the end of the path.
#[derive(Debug, Clone)]
struct Fault {
    path: Vec<String>,
    message: String,
    missing: Option<String>,
}

/// `ajv.errorsText(errors)`: `data` and each error's instance path before its message.
fn errors_text(faults: &[Fault]) -> String {
    faults
        .iter()
        .map(|fault| {
            let pointer: String = fault
                .path
                .iter()
                .map(|part| format!("/{}", part.replace('~', "~0").replace('/', "~1")))
                .collect();
            format!("data{pointer} {}", fault.message)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A dialect's meta-schema and its vocabularies, as ajv bundles them (`ajv/dist/refs`), by
/// `$id`; the first is the one `$dynamicRef: "#meta"` (2020-12) and `$recursiveRef: "#"`
/// (2019-09) name.
fn meta_documents(dialect: Dialect) -> &'static [(String, Value)] {
    fn read(texts: &[&str]) -> Vec<(String, Value)> {
        texts
            .iter()
            .map(|text| {
                let document: Value = serde_json::from_str(text).expect("a bundled meta-schema");
                let id = document["$id"].as_str().unwrap_or_default().to_owned();
                (id, document)
            })
            .collect()
    }
    static META_2020: OnceLock<Vec<(String, Value)>> = OnceLock::new();
    static META_2019: OnceLock<Vec<(String, Value)>> = OnceLock::new();
    static META_07: OnceLock<Vec<(String, Value)>> = OnceLock::new();
    match dialect {
        Dialect::Draft2020 => META_2020.get_or_init(|| {
            read(&[
                include_str!("meta/schema.json"),
                include_str!("meta/core.json"),
                include_str!("meta/applicator.json"),
                include_str!("meta/unevaluated.json"),
                include_str!("meta/validation.json"),
                include_str!("meta/meta-data.json"),
                include_str!("meta/format-annotation.json"),
                include_str!("meta/content.json"),
            ])
        }),
        Dialect::Draft2019 => META_2019.get_or_init(|| {
            read(&[
                include_str!("meta-2019-09/schema.json"),
                include_str!("meta-2019-09/core.json"),
                include_str!("meta-2019-09/applicator.json"),
                include_str!("meta-2019-09/validation.json"),
                include_str!("meta-2019-09/meta-data.json"),
                include_str!("meta-2019-09/format.json"),
                include_str!("meta-2019-09/content.json"),
            ])
        }),
        Dialect::Draft07 => META_07.get_or_init(|| read(&[include_str!("meta-draft-07.json")])),
    }
}

/// What a URI into `json-schema.org` names, for the ajv that reads `dialect`.
enum MetaTarget {
    /// One of the meta-schema documents that ajv registers ([`meta_documents`]), whole, or
    /// `http://json-schema.org/schema`, which it registers as another name for the first.
    Document(usize),
    /// A JSON pointer into one, to a schema nothing below which (its own `#/` references
    /// followed) has a dynamic keyword, an `$id` or an anchor: ajv compiles it into a function
    /// apart under the meta-schema's root, which runs as the schema itself does, since nothing
    /// in it reads `dynamicAnchors` or a base.
    Pointer(usize, &'static Value),
    /// A JSON pointer into one that lands nowhere: ajv's `MissingRefError`.
    Missing,
    /// Any other fragment into one: ajv's function for a pointer whose target holds
    /// `$dynamicRef: "#meta"` calls that target itself, which is not read here, and it throws
    /// for an anchor.
    Fragment,
    /// Nothing ajv registers: its `MissingRefError`.
    Unregistered,
}

fn meta_target(dialect: Dialect, uri: &str) -> MetaTarget {
    let (address, fragment) = uri.split_once('#').unwrap_or((uri, ""));
    let index = if address == "http://json-schema.org/schema" {
        Some(0)
    } else {
        meta_documents(dialect)
            .iter()
            .position(|(id, _)| id.strip_suffix('#').unwrap_or(id) == address)
    };
    match index {
        Some(index) if fragment.is_empty() => MetaTarget::Document(index),
        Some(index) => match meta_pointer(dialect, index, fragment) {
            Ok(Some(target)) => MetaTarget::Pointer(index, target),
            Ok(None) => MetaTarget::Fragment,
            Err(()) => MetaTarget::Missing,
        },
        None => MetaTarget::Unregistered,
    }
}

/// The schema `fragment` points at in meta-schema document `index`, where nothing below it,
/// its `#/` references followed, has a dynamic keyword, an `$id` or an anchor; `Err` where an
/// object along the pointer has no such property (`getJsonPointer` reads `undefined`).
#[allow(clippy::result_unit_err)]
fn meta_pointer(
    dialect: Dialect,
    index: usize,
    fragment: &str,
) -> Result<Option<&'static Value>, ()> {
    fn at<'v>(root: &'v Value, fragment: &str) -> Result<Option<&'v Value>, ()> {
        let Some(pointer) = fragment.strip_prefix('/') else {
            return Ok(None);
        };
        let mut at = root;
        for part in pointer.split('/') {
            let part = part.replace("~1", "/").replace("~0", "~");
            at = match at {
                Value::Object(fields) => match fields.get(&part) {
                    Some(next) => next,
                    None if OBJECT_PROTOTYPE.contains(&part.as_str()) => return Ok(None),
                    None => return Err(()),
                },
                Value::Array(items) => {
                    match part.parse::<usize>().ok().filter(|n| n.to_string() == part) {
                        Some(n) => items.get(n).ok_or(())?,
                        None => return Ok(None),
                    }
                }
                _ => return Ok(None),
            };
        }
        Ok(at.is_object().then_some(at))
    }
    fn plain(root: &Value, value: &Value, seen: &mut HashSet<*const Value>) -> bool {
        if !seen.insert(std::ptr::from_ref(value)) {
            return true;
        }
        match value {
            Value::Array(values) => values.iter().all(|value| plain(root, value, seen)),
            Value::Object(fields) => fields.iter().all(|(key, value)| match key.as_str() {
                "$dynamicRef" | "$dynamicAnchor" | "$recursiveRef" | "$recursiveAnchor" | "$id"
                | "id" | "$anchor" => false,
                "$ref" => value
                    .as_str()
                    .and_then(|reference| reference.strip_prefix('#'))
                    .and_then(|fragment| at(root, fragment).ok().flatten())
                    .is_some_and(|target| plain(root, target, seen)),
                _ => plain(root, value, seen),
            }),
            _ => true,
        }
    }
    let root = &meta_documents(dialect)[index].1;
    Ok(at(root, fragment)?.filter(|target| plain(root, target, &mut HashSet::new())))
}

/// A compiled pattern, by its source; `None` where [`pattern`] cannot read it.
fn regex(source: &str) -> Option<Rc<pattern::Pattern>> {
    thread_local! {
        static COMPILED: RefCell<HashMap<String, Option<Rc<pattern::Pattern>>>> = RefCell::new(HashMap::new());
    }
    COMPILED.with(|compiled| {
        let mut compiled = compiled.borrow_mut();
        if let Some(held) = compiled.get(source) {
            return held.clone();
        }
        if compiled.len() >= 512 {
            compiled.clear();
        }
        let made = pattern::compile(source).map(Rc::new);
        compiled.insert(source.to_owned(), made.clone());
        made
    })
}

/// Where a JSON pointer in a reference lands (`getJsonPointer`).
enum Pointed<'a> {
    Found(usize, &'a Value),
    /// One of the dialect's meta-schema documents ([`meta_documents`]), by index: ajv's own
    /// compiled function for it.
    Meta(usize),
    /// A schema in one, by the document's index ([`MetaTarget::Pointer`]).
    MetaPointer(usize, &'static Value),
    /// Nothing there: ajv throws its `MissingRefError`.
    Missing,
    /// Somewhere JavaScript's property reads go that this does not follow.
    Unread,
}

/// The documents a reference may land in, by base URI, and the dialect they are read in. A
/// document with an `$id` or an `$anchor` is one document whose references go through its
/// [`ids::Registry`], and a `doc` is then the index of a base the registry holds.
struct Scope<'a> {
    documents: Vec<(&'a str, &'a Value)>,
    dialect: Dialect,
    ids: Option<ids::Registry<'a>>,
    /// The dynamic anchors the first document's root sets ([`dynamic::root_anchors`]).
    anchors: HashSet<String>,
    /// The schema whose compiled function is running: what ajv's `validateName` names.
    function: Cell<(usize, &'a Value)>,
    /// The order the document's dynamic references turn on, where they turn on one.
    dynamic: Option<dynamic::Anchors<'a>>,
    /// The functions running, each with the value it runs on and how many dynamic anchors were
    /// set when it was called: one called again so is a recursion that never ends.
    active: RefCell<HashSet<(usize, *const Value, *const Value, usize)>>,
    /// What ajv's validator threw, if it threw: [`STACK_OVERFLOW`] where one such function was
    /// called again, or `patternProperties`' TypeError ([`evaluated`]). Nothing after counts.
    thrown: RefCell<Option<String>>,
    /// Whether a pattern's test was not settled within [`js_regex`]'s limits, or a value met
    /// what is not followed here: what it comes to is the backend's, and nothing after counts.
    unsettled: Cell<bool>,
    /// How deep the walk is in what ajv compiles without `allErrors` (an `if`'s condition,
    /// `not`), where a schema stops at its first failing keyword.
    strict: Cell<usize>,
    /// For each schema whose `$ref` calls a function compiled apart, whether that function was
    /// still being compiled when the reference was ([`Scope::recursive_site`]); `None` where the
    /// compile was not followed, and for a site compiled both ways.
    sites: OnceCell<Option<HashMap<*const Value, Option<bool>>>>,
    /// For each loop of the running function's generated code around the code running,
    /// innermost last, what its earlier passes left in the variables their code declared
    /// (`None`: not known here) ([`Scope::looped`]).
    frames: RefCell<Vec<Option<Rc<evaluated::Env>>>>,
    /// For each such loop, what its running pass has left so far.
    collectors: RefCell<Vec<Option<evaluated::Env>>>,
    /// The inlined references the running code was reached through, mixed ([`Scope::var`]).
    chain: Cell<u64>,
    /// How deep [`Scope::state`] is: what it validates again to learn a branch's outcome ran
    /// once already, and is not a pass of its own.
    replaying: Cell<usize>,
}

/// One loop of ajv's generated code (`for`, `for…in`) over items or keys, its subschema run
/// on some of them: what its passes so far left in the variables their code declared.
pub(super) struct Loop {
    env: Option<Rc<evaluated::Env>>,
}

impl Default for Loop {
    fn default() -> Self {
        Self {
            env: Some(Rc::default()),
        }
    }
}

/// Puts back [`Scope::replaying`] as [`Scope::state`] returns.
pub(super) struct Replaying<'s>(&'s Cell<usize>);

impl Drop for Replaying<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

impl<'a> Scope<'a> {
    /// The meta-schema a document in `dialect` is judged against (`validateSchema`), read in
    /// that same dialect.
    fn meta(dialect: Dialect) -> Scope<'static> {
        Scope::meta_at(dialect, 0)
    }

    /// The meta-schema document `index` of `dialect`'s as a `$ref` to it runs: ajv's function
    /// for that document, its own `$dynamicAnchor` set first (so its `"#meta"` calls itself),
    /// the others reached by their ids.
    fn meta_at(dialect: Dialect, index: usize) -> Scope<'static> {
        let all = meta_documents(dialect);
        let documents: Vec<(&str, &Value)> = std::iter::once(&all[index])
            .chain(
                all.iter()
                    .enumerate()
                    .filter(|(at, _)| *at != index)
                    .map(|(_, held)| held),
            )
            .map(|(id, document)| (id.as_str(), document))
            .collect();
        Scope::new(documents, dialect, None)
    }

    fn new(
        documents: Vec<(&'a str, &'a Value)>,
        dialect: Dialect,
        ids: Option<ids::Registry<'a>>,
    ) -> Scope<'a> {
        let root = documents[0].1;
        Scope {
            documents,
            dialect,
            ids,
            anchors: dynamic::root_anchors(dialect, root),
            function: Cell::new((0, root)),
            dynamic: None,
            active: RefCell::new(HashSet::new()),
            thrown: RefCell::new(None),
            unsettled: Cell::new(false),
            strict: Cell::new(0),
            sites: OnceCell::new(),
            frames: RefCell::new(Vec::new()),
            collectors: RefCell::new(Vec::new()),
            chain: Cell::new(0),
            replaying: Cell::new(0),
        }
    }

    /// What `getJsonPointer` makes of a pointer's target: one holding nothing but a `$ref` to
    /// another pointer is that pointer's target in turn, unless that is the root. A chain that
    /// comes back to a target it passed recurses until JavaScript's stack is full.
    pub(super) fn followed(
        &self,
        mut target: usize,
        mut schema: &'a Value,
    ) -> Result<(usize, &'a Value), Compiled> {
        let mut passed = HashSet::new();
        loop {
            if !passed.insert(std::ptr::from_ref(schema)) {
                return Err(Compiled::Throws(STACK_OVERFLOW.into()));
            }
            let Value::Object(keywords) = schema else {
                break;
            };
            let Some(reference) = keywords.get("$ref").and_then(Value::as_str) else {
                break;
            };
            if !reference.starts_with("#/") || has_rules_but_ref(self.dialect, keywords) {
                break;
            }
            match self.resolve(target, reference) {
                Pointed::Found(next, found)
                    if self
                        .documents
                        .get(next)
                        .is_some_and(|(_, root)| !std::ptr::eq(found, *root)) =>
                {
                    (target, schema) = (next, found);
                }
                _ => break,
            }
        }
        Ok((target, schema))
    }

    /// Whether the function `site`'s `$ref` calls was still being compiled when ajv compiled
    /// the reference: `callRef` then finds no `sch.validate` to read what it evaluated from, and
    /// reads `validate.evaluated` when the call returns. `None` where that is not known here.
    fn recursive_site(&self, site: &Value) -> Option<bool> {
        self.sites
            .get_or_init(|| {
                let root = self.documents[0].1;
                let mut walk = Walk::new(self, root, true);
                walk.schema(0, root).ok()?;
                Some(walk.sites)
            })
            .as_ref()?
            .get(&std::ptr::from_ref(site))
            .copied()
            .flatten()
    }

    /// `sub` where ajv compiles the schema without `allErrors`.
    fn strict_sub(
        &self,
        doc: usize,
        schema: &Value,
        data: &Value,
        path: &mut Vec<String>,
        depth: usize,
    ) -> bool {
        self.strict.set(self.strict.get() + 1);
        let valid = self.sub(doc, schema, data, path, &mut Vec::new(), depth);
        self.strict.set(self.strict.get() - 1);
        valid
    }

    /// ajv's validator throws `message`, unless it already threw. What [`Scope::state`] runs
    /// again to learn a branch's outcome may run code before its turn: what that throws is
    /// thrown where the code's own turn comes, which another throw may come before.
    fn throw(&self, message: impl Into<String>) {
        if self.replaying.get() > 0 {
            return;
        }
        let mut thrown = self.thrown.borrow_mut();
        if thrown.is_none() {
            *thrown = Some(message.into());
        }
    }

    fn has_thrown(&self) -> bool {
        self.thrown.borrow().is_some()
    }

    /// `pattern.test(text)`; where that is not settled, `false`, and the run is
    /// [`Scope::unsettled`].
    fn test(&self, pattern: &pattern::Pattern, text: &str) -> bool {
        pattern.test(text).unwrap_or_else(|| {
            self.unsettled.set(true);
            false
        })
    }

    /// A document [`compile`] has vouched for.
    fn document(document: &'a Value) -> Scope<'a> {
        let dialect = Dialect::declared(document);
        let ids = ids::needed(document)
            .then(|| ids::Registry::build(document, dialect).ok())
            .flatten();
        let mut scope = Scope::new(vec![("", document)], dialect, ids);
        scope.dynamic = dynamic::Anchors::of(&scope, document);
        scope
    }

    /// Every error the first document reports for `data`.
    fn judge(&self, data: &Value) -> Vec<Fault> {
        let mut faults = Vec::new();
        let mut path = Vec::new();
        self.check(0, self.documents[0].1, data, &mut path, &mut faults, 0);
        faults
    }

    /// `$ref` from a schema in document `doc`: the document and schema it names.
    fn resolve(&self, doc: usize, reference: &str) -> Pointed<'a> {
        if let Some(ids) = &self.ids {
            return match ids.reference(doc, reference) {
                Ok(Some((target, schema))) => Pointed::Found(target, schema),
                Ok(None) => Pointed::Missing,
                Err(Compiled::Unknown(ids::META_REFERENCE)) => {
                    match ids
                        .resolved(doc, reference)
                        .map(|uri| meta_target(self.dialect, &uri))
                    {
                        Ok(MetaTarget::Document(index)) => Pointed::Meta(index),
                        Ok(MetaTarget::Pointer(index, target)) => {
                            Pointed::MetaPointer(index, target)
                        }
                        Ok(MetaTarget::Unregistered | MetaTarget::Missing) => Pointed::Missing,
                        _ => Pointed::Unread,
                    }
                }
                Err(_) => Pointed::Unread,
            };
        }
        let (address, fragment) = reference.split_once('#').unwrap_or((reference, ""));
        let target = if address.is_empty() {
            doc
        } else {
            let base = self.documents[doc].0;
            let resolved = match base.rfind('/') {
                Some(at) => format!("{}{address}", &base[..=at]),
                None => address.to_owned(),
            };
            match self.documents.iter().position(|(id, _)| *id == resolved) {
                Some(found) => found,
                None => return Pointed::Missing,
            }
        };
        let root = self.documents[target].1;
        if fragment.is_empty() || fragment == "/" {
            return Pointed::Found(target, root);
        }
        let Some(pointer) = fragment.strip_prefix('/') else {
            return Pointed::Unread;
        };
        let mut at = root;
        for part in pointer.split('/') {
            let part = part.replace("~1", "/").replace("~0", "~");
            at = match at {
                Value::Bool(_) => return Pointed::Missing,
                Value::Object(fields) => match fields.get(&part) {
                    Some(next) => next,
                    None if OBJECT_PROTOTYPE.contains(&part.as_str()) => return Pointed::Unread,
                    None => return Pointed::Missing,
                },
                Value::Array(items) => {
                    match part.parse::<usize>().ok().filter(|n| n.to_string() == part) {
                        Some(index) => match items.get(index) {
                            Some(next) => next,
                            None => return Pointed::Missing,
                        },
                        None => return Pointed::Unread,
                    }
                }
                _ => return Pointed::Unread,
            };
        }
        match at {
            Value::Object(_) | Value::Bool(_) => Pointed::Found(target, at),
            _ => Pointed::Unread,
        }
    }

    /// Whether `schema` passes `data`, its errors (if any) added to `out`.
    fn sub(
        &self,
        doc: usize,
        schema: &Value,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) -> bool {
        let before = out.len();
        self.check(doc, schema, data, path, out, depth + 1);
        if self.stops(out, before) {
            // Its code may have stopped before what declared a variable.
            self.forget(schema);
        } else {
            self.leave(doc, schema, data, depth);
        }
        out.len() == before
    }

    /// The same, at `data`'s child `part`.
    #[allow(clippy::too_many_arguments)]
    fn child(
        &self,
        doc: usize,
        schema: &Value,
        data: &Value,
        part: &str,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) -> bool {
        path.push(part.to_owned());
        let valid = self.sub(doc, schema, data, path, out, depth);
        path.pop();
        valid
    }

    /// [`Scope::child`] as a pass of `pass`'s loop. ajv declares a context's variables with
    /// `var`, so one whose declaration this pass skips holds what an earlier pass left, or an
    /// earlier pass of a loop further out: what each context's code leaves is learnt as it ends
    /// ([`Scope::sub`]), and gathered for the pass.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn looped(
        &self,
        pass: &mut Loop,
        doc: usize,
        schema: &Value,
        data: &Value,
        part: &str,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) -> bool {
        self.frames.borrow_mut().push(pass.env.clone());
        self.collectors
            .borrow_mut()
            .push(Some(evaluated::Env::default()));
        let valid = self.child(doc, schema, data, part, path, out, depth);
        let left = self.collectors.borrow_mut().pop().flatten();
        self.frames.borrow_mut().pop();
        pass.env = match (pass.env.take(), &left) {
            (Some(env), Some(left)) => {
                let mut next = Rc::unwrap_or_clone(env);
                next.extend(left);
                Some(Rc::new(next))
            }
            _ => None,
        };
        // The pass ran inside the loop further out's.
        if let Some(outer) = self.collectors.borrow_mut().last_mut() {
            match (outer.as_mut(), left) {
                (Some(outer), Some(left)) => outer.extend(&left),
                (_, None) => *outer = None,
                (None, Some(_)) => {}
            }
        }
        valid
    }

    /// What `schema`'s code left in its variables as it ended on `data`, for the passes of the
    /// loops around it.
    /// Where a context's code stopped early ([`Scope::stops`]): what its variables hold where
    /// it ends is not followed, and a later pass that reads one is left to the backend.
    fn forget(&self, schema: &Value) {
        if self.replaying.get() > 0 || !self.tracks() || !declares(schema) {
            return;
        }
        if let Some(collector) = self.collectors.borrow_mut().last_mut() {
            *collector = None;
        }
    }

    fn leave(&self, doc: usize, schema: &Value, data: &Value, depth: usize) {
        if self.replaying.get() > 0
            || self.collectors.borrow().is_empty()
            || !self.tracks()
            || !declares(schema)
            || self.has_thrown()
            || self.unsettled.get()
        {
            return;
        }
        let left = match self.state(doc, schema, Some(data), depth, false) {
            Ok(state) if !state.carried_props && !state.carried_items => Some(state.finals),
            _ => None,
        };
        if let Some(collector) = self.collectors.borrow_mut().last_mut() {
            match (collector.as_mut(), left) {
                (Some(collector), Some(left)) => collector.extend(&left),
                (_, None) => *collector = None,
                (None, Some(_)) => {}
            }
        }
    }

    /// `run` as a call of a function of its own, whose variables start afresh. ajv compiles
    /// every function with the instance's `allErrors`: code that stops at the first failure
    /// (inside `not`, an `if`'s condition) stops only where it is inlined, and a function it
    /// calls runs every keyword.
    pub(super) fn in_function<T>(&self, run: impl FnOnce() -> T) -> T {
        let frames = self.frames.replace(Vec::new());
        let collectors = self.collectors.replace(Vec::new());
        let chain = self.chain.replace(0);
        let strict = self.strict.replace(0);
        let done = run();
        self.frames.replace(frames);
        self.collectors.replace(collectors);
        self.chain.set(chain);
        self.strict.set(strict);
        done
    }

    /// `run` as the code of a `$ref` at `site` inlined into the running function.
    pub(super) fn inlined<T>(&self, site: &Value, run: impl FnOnce() -> T) -> T {
        let outer = self.chain.get();
        let at = std::ptr::from_ref(site) as u64;
        self.chain
            .set((outer ^ at).wrapping_mul(0x0100_0000_01b3).rotate_left(29));
        let done = run();
        self.chain.set(outer);
        done
    }

    /// The variable `origin` declares in `at`'s context, where the running code is.
    pub(super) fn var(&self, at: usize, origin: usize) -> evaluated::Var {
        (at, origin, self.chain.get())
    }

    /// [`Scope::state`] is running until the guard drops.
    pub(super) fn enter_state(&self) -> Replaying<'_> {
        self.replaying.set(self.replaying.get() + 1);
        Replaying(&self.replaying)
    }

    /// What a declaration that does not run leaves in its variable (read by `of`): what the
    /// code last left there, in the innermost loop around it whose earlier passes ran it;
    /// `undefined` where none did. Not known (`false`) where a loop's earlier pass was not
    /// followed.
    fn carried<T: Clone>(
        &self,
        undefined: T,
        of: impl Fn(&evaluated::Env) -> Option<&T>,
    ) -> (T, bool) {
        for frame in self.frames.borrow().iter().rev() {
            match frame {
                None => return (undefined, false),
                Some(env) => {
                    if let Some(value) = of(env) {
                        return (value.clone(), true);
                    }
                }
            }
        }
        (undefined, true)
    }

    pub(super) fn carried_props(&self, var: evaluated::Var) -> (evaluated::Keys, bool) {
        self.carried(evaluated::Keys::Undefined, |env| env.props.get(&var))
    }

    pub(super) fn carried_items(&self, var: evaluated::Var) -> (evaluated::Upto, bool) {
        self.carried(evaluated::Upto::Undefined, |env| env.items.get(&var))
    }

    /// Where what a context evaluated took a carried variable whose value is not known here:
    /// left to the backend.
    fn unknown(&self, carried: bool) -> bool {
        if carried {
            self.unsettled.set(true);
        }
        carried
    }

    fn fault(&self, path: &[String], out: &mut Vec<Fault>, message: impl Into<String>) {
        out.push(Fault {
            path: path.to_vec(),
            message: message.into(),
            missing: None,
        });
    }

    #[allow(clippy::too_many_lines)]
    fn check(
        &self,
        doc: usize,
        schema: &Value,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        if depth > 4096 || self.has_thrown() || self.unsettled.get() {
            return;
        }
        let keywords = match schema {
            Value::Bool(true) => return,
            Value::Bool(false) => {
                self.fault(path, out, "boolean schema is false");
                return;
            }
            Value::Object(keywords) => keywords,
            _ => return,
        };
        if !has_rules(self.dialect, keywords) {
            return;
        }
        let outer = doc;
        let doc = match &self.ids {
            Some(ids) => ids.enter(doc, schema).unwrap_or(doc),
            None => doc,
        };
        // `getSchemaTypes` and `coerceAndCheckDataType`.
        let declared = declared_types(keywords);
        let mut types = declared.clone();
        if !types.contains(&"null") && keywords.get("nullable") == Some(&Value::Bool(true)) {
            types.push("null");
        }
        let grouped = match types.as_slice() {
            [kind] => Group::of(kind).filter(|group| group.used(self.dialect, keywords)),
            _ => None,
        };
        let type_error = || match keywords.get("type") {
            Some(Value::String(kind)) => format!("must be {kind}"),
            _ => format!("must be {}", declared.join(",")),
        };
        // `_errs`, which every group after the first reads (`errors === _errs`).
        let start = out.len();
        if !types.is_empty() && grouped.is_none() && !types.iter().any(|kind| is_type(kind, data)) {
            self.fault(path, out, type_error());
        }
        if keywords.contains_key("$ref") && !has_rules_but_ref(self.dialect, keywords) {
            self.reference(doc, schema, &keywords["$ref"], data, path, out, depth);
            return;
        }

        // The keywords for any value: a type error does not stop them, as it stops the groups
        // after them.
        let any_from = out.len();
        if self.dynamic_keywords(doc, schema, keywords, data, path, out, depth) {
            self.any_value(doc, schema, keywords, data, path, out, depth, any_from);
        }

        for group in Group::ALL {
            if self.stops(out, start) {
                return;
            }
            if !group.used(self.dialect, keywords) {
                continue;
            }
            let holds = match group {
                Group::Object => data.is_object(),
                _ => is_type(group.name(), data),
            };
            if !holds {
                if grouped == Some(group) {
                    self.fault(path, out, type_error());
                }
                continue;
            }
            let group_from = out.len();
            match group {
                Group::Number => self.number(keywords, data, path, out),
                Group::String => self.string(keywords, data, path, out),
                Group::Array => self.array(doc, keywords, data, path, out, depth),
                Group::Object => {
                    let unset = self.props_unset(outer, schema, keywords, data, depth);
                    self.object(doc, keywords, data, unset, path, out, depth);
                }
            }
            // The unevaluated vocabulary closes its type's group, reading what the context
            // evaluated before it.
            let rest = match group {
                Group::Array => keywords.get("unevaluatedItems"),
                Group::Object => keywords.get("unevaluatedProperties"),
                _ => None,
            };
            if let Some(rest) = rest.filter(|_| self.tracks() && !self.stops(out, group_from)) {
                // What the compile could not tell (a function's names read from an object every
                // call shares) is left to the backend.
                let Ok(before) = self.state(outer, schema, Some(data), depth, false) else {
                    self.unsettled.set(true);
                    return;
                };
                let carried = match data {
                    Value::Array(_) => before.carried_items,
                    _ => before.carried_props,
                };
                if self.unknown(carried) {
                    return;
                }
                match data {
                    Value::Array(items) => {
                        self.unevaluated_items(
                            doc,
                            rest,
                            items,
                            before.items_read,
                            path,
                            out,
                            depth,
                        );
                    }
                    Value::Object(fields) => self.unevaluated_properties(
                        doc,
                        rest,
                        fields,
                        &before.props,
                        path,
                        out,
                        depth,
                    ),
                    _ => {}
                }
            }
        }
    }

    /// The group for any value after the dynamic keywords: `$ref`, `const`, `enum`, `not`, the
    /// unions, `if`.
    #[allow(clippy::too_many_arguments)]
    fn any_value(
        &self,
        doc: usize,
        schema: &Value,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
        from: usize,
    ) {
        if let Some(reference) = keywords.get("$ref") {
            self.reference(doc, schema, reference, data, path, out, depth);
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(constant) = keywords.get("const")
            && (is_function(data) || !js_equal(constant, data))
        {
            self.fault(path, out, "must be equal to constant");
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Array(allowed)) = keywords.get("enum")
            && (is_function(data) || !allowed.iter().any(|value| js_equal(value, data)))
        {
            self.fault(path, out, "must be equal to one of the allowed values");
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(not) = keywords.get("not")
            && (always_valid(self.dialect, not) || self.strict_sub(doc, not, data, path, depth))
        {
            self.fault(path, out, "must NOT be valid");
        }
        if self.stops(out, from) {
            return;
        }
        // `validateUnion`: without `opts.unevaluated` (draft-07), an `anyOf` with a branch that
        // always passes compiles to nothing.
        if let Some(Value::Array(branches)) = keywords.get("anyOf")
            && !(self.dialect == Dialect::Draft07
                && branches
                    .iter()
                    .any(|branch| always_valid(self.dialect, branch)))
        {
            let before = out.len();
            let mut valid = false;
            for branch in branches {
                if self.sub(doc, branch, data, path, out, depth) {
                    valid = true;
                    // `opts.unevaluated` (2019-09, 2020-12) runs every branch to learn what each
                    // evaluated, which shows where a later branch sets a dynamic anchor or
                    // comes back to the same value; `Ajv` (draft-07) stops at the first.
                    if self.dialect == Dialect::Draft07 {
                        break;
                    }
                }
            }
            if valid {
                out.truncate(before);
            } else {
                self.fault(path, out, "must match a schema in anyOf");
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Array(branches)) = keywords.get("oneOf") {
            let before = out.len();
            let mut valid = false;
            for (index, branch) in branches.iter().enumerate() {
                let passes = always_valid(self.dialect, branch)
                    || self.sub(doc, branch, data, path, out, depth);
                if index > 0 && passes && valid {
                    valid = false;
                    break;
                }
                if passes {
                    valid = true;
                }
            }
            if valid {
                out.truncate(before);
            } else {
                self.fault(path, out, "must match exactly one schema in oneOf");
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Array(branches)) = keywords.get("allOf") {
            for branch in branches {
                if self.stops(out, from) {
                    return;
                }
                if !always_valid(self.dialect, branch) {
                    self.sub(doc, branch, data, path, out, depth);
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(condition) = keywords.get("if") {
            let clause = |name: &'static str| {
                keywords
                    .get(name)
                    .filter(|clause| !always_valid(self.dialect, clause))
                    .map(|clause| (name, clause))
            };
            let (then, otherwise) = (clause("then"), clause("else"));
            if then.is_some() || otherwise.is_some() {
                let holds = self.strict_sub(doc, condition, data, path, depth);
                if let Some((name, clause)) = if holds { then } else { otherwise }
                    && !self.sub(doc, clause, data, path, out, depth)
                {
                    self.fault(path, out, format!("must match \"{name}\" schema"));
                }
            }
        }
    }

    /// Whether the code stops here: where ajv compiles without `allErrors` (an `if`'s
    /// condition, `not`), a keyword that fails puts the rest of its group under a test that
    /// does not hold, a loop over items or keys breaks at the first that fails, and a group
    /// with errors (`errors === _errs`) stops the groups after it. `from` is where what may
    /// stop it began.
    fn stops(&self, out: &[Fault], from: usize) -> bool {
        self.strict.get() > 0 && out.len() > from
    }

    #[allow(clippy::too_many_arguments)]
    fn reference(
        &self,
        doc: usize,
        site: &Value,
        reference: &Value,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let Some(reference) = reference.as_str() else {
            return;
        };
        match self.resolve(doc, reference) {
            Pointed::Found(target, schema) => {
                // A function of its own (`callRef`), or inlined into this one.
                // Where ids are registered, a URI naming the root is its function too.
                let apart = reference == "#"
                    || reference == "#/"
                    || (self.ids.is_some() && std::ptr::eq(schema, self.documents[0].1))
                    || self
                        .followed(target, schema)
                        .is_ok_and(|(_, schema)| evaluated::has_ref(schema));
                if apart {
                    self.in_function(|| self.call((target, schema), data, path, out, depth));
                } else {
                    self.inlined(site, || self.call((target, schema), data, path, out, depth));
                }
            }
            Pointed::Meta(index) => {
                let meta = Scope::meta_at(self.dialect, index);
                meta.check(0, meta.documents[0].1, data, path, out, depth + 1);
            }
            Pointed::MetaPointer(index, target) => {
                let meta = Scope::meta_at(self.dialect, index);
                // Inlined where nothing in it refers (`inlineRef`), and so as strict as here;
                // otherwise a function of its own.
                if !evaluated::has_ref(target) {
                    meta.strict.set(self.strict.get());
                }
                meta.check(0, target, data, path, out, depth + 1);
            }
            Pointed::Missing | Pointed::Unread => {}
        }
    }

    fn number(
        &self,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &[String],
        out: &mut Vec<Fault>,
    ) {
        let value = data.as_f64().unwrap_or(f64::NAN);
        let bound = |keyword: &str| keywords.get(keyword).and_then(Value::as_f64);
        let limits: [Limit; 4] = [
            ("maximum", "<=", |value, limit| value > limit),
            ("minimum", ">=", |value, limit| value < limit),
            ("exclusiveMaximum", "<", |value, limit| value >= limit),
            ("exclusiveMinimum", ">", |value, limit| value <= limit),
        ];
        for (keyword, shown, fails) in limits {
            if let Some(limit) = bound(keyword)
                && (fails(value, limit) || value.is_nan())
            {
                self.fault(
                    path,
                    out,
                    format!("must be {shown} {}", js_number(&keywords[keyword])),
                );
            }
        }
        if let Some(divisor) = bound("multipleOf")
            && (divisor == 0.0 || !whole(value / divisor))
        {
            self.fault(
                path,
                out,
                format!("must be multiple of {}", js_number(&keywords["multipleOf"])),
            );
        }
    }

    fn string(
        &self,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &[String],
        out: &mut Vec<Fault>,
    ) {
        let text = data.as_str().unwrap_or_default();
        let length = text.chars().count() as f64;
        for (keyword, comparison) in [("maxLength", "more"), ("minLength", "fewer")] {
            let Some(limit) = keywords.get(keyword).and_then(Value::as_f64) else {
                continue;
            };
            let fails = if keyword == "maxLength" {
                length > limit
            } else {
                length < limit
            };
            if fails {
                self.fault(
                    path,
                    out,
                    format!(
                        "must NOT have {comparison} than {} characters",
                        js_number(&keywords[keyword])
                    ),
                );
            }
        }
        if let Some(Value::String(source)) = keywords.get("pattern")
            && regex(source).is_some_and(|pattern| !self.test(&pattern, text))
        {
            self.fault(path, out, format!("must match pattern \"{source}\""));
        }
    }

    fn array(
        &self,
        doc: usize,
        keywords: &Map<String, Value>,
        data: &Value,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let items = data.as_array().map(Vec::as_slice).unwrap_or_default();
        let count = items.len() as f64;
        let from = out.len();
        for (keyword, comparison) in [("maxItems", "more"), ("minItems", "fewer")] {
            let Some(limit) = keywords.get(keyword).and_then(Value::as_f64) else {
                continue;
            };
            let fails = if keyword == "maxItems" {
                count > limit
            } else {
                count < limit
            };
            if fails {
                self.fault(
                    path,
                    out,
                    format!(
                        "must NOT have {comparison} than {} items",
                        js_number(&keywords[keyword])
                    ),
                );
            }
        }
        if self.stops(out, from) {
            return;
        }
        if self.dialect.tuples_in_items() {
            self.tuple_in_items(doc, keywords, items, path, out, depth);
        } else {
            self.prefix_items(doc, keywords, items, path, out, depth);
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(contains) = keywords.get("contains") {
            self.contains(doc, keywords, contains, items, path, out, depth);
        }
        if self.stops(out, from) {
            return;
        }
        if keywords.get("uniqueItems") == Some(&Value::Bool(true)) {
            self.unique(keywords, items, path, out);
        }
    }

    /// `additionalItems`, then `items` (draft-07 and 2019-09): a list of schemas is a tuple,
    /// `additionalItems` what may come past it; a schema is every item's.
    fn tuple_in_items(
        &self,
        doc: usize,
        keywords: &Map<String, Value>,
        items: &[Value],
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let tuple = keywords.get("items").and_then(Value::as_array);
        let from = out.len();
        // `validateAdditionalItems`, which reads nothing unless `items` is a tuple.
        if let (Some(tuple), Some(additional)) = (tuple, keywords.get("additionalItems")) {
            if additional == &Value::Bool(false) {
                if items.len() > tuple.len() {
                    self.fault(
                        path,
                        out,
                        format!("must NOT have more than {} items", tuple.len()),
                    );
                }
            } else if additional.is_object() && !always_valid(self.dialect, additional) {
                let mut pass = Loop::default();
                for (index, item) in items.iter().enumerate().skip(tuple.len()) {
                    if self.stops(out, from) {
                        break;
                    }
                    let part = index.to_string();
                    self.looped(&mut pass, doc, additional, item, &part, path, out, depth);
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        match (tuple, keywords.get("items")) {
            // `validateTuple`.
            (Some(tuple), _) => {
                for (index, (schema, item)) in tuple.iter().zip(items).enumerate() {
                    if self.stops(out, from) {
                        break;
                    }
                    if !always_valid(self.dialect, schema) {
                        self.child(doc, schema, item, &index.to_string(), path, out, depth);
                    }
                }
            }
            (None, Some(each)) if !always_valid(self.dialect, each) => {
                let mut pass = Loop::default();
                for (index, item) in items.iter().enumerate() {
                    if self.stops(out, from) {
                        break;
                    }
                    let part = index.to_string();
                    self.looped(&mut pass, doc, each, item, &part, path, out, depth);
                }
            }
            _ => {}
        }
    }

    /// `prefixItems`, then `items` past them (2020-12).
    fn prefix_items(
        &self,
        doc: usize,
        keywords: &Map<String, Value>,
        items: &[Value],
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let prefix = keywords.get("prefixItems").and_then(Value::as_array);
        let from = out.len();
        if let Some(prefix) = prefix {
            for (index, (schema, item)) in prefix.iter().zip(items).enumerate() {
                if self.stops(out, from) {
                    break;
                }
                if !always_valid(self.dialect, schema) {
                    self.child(doc, schema, item, &index.to_string(), path, out, depth);
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(each) = keywords.get("items")
            && !always_valid(self.dialect, each)
        {
            match prefix {
                // `validateAdditionalItems`: past the tuple.
                Some(prefix) => {
                    if each == &Value::Bool(false) {
                        if items.len() > prefix.len() {
                            self.fault(
                                path,
                                out,
                                format!("must NOT have more than {} items", prefix.len()),
                            );
                        }
                    } else if each.is_object() {
                        let mut pass = Loop::default();
                        for (index, item) in items.iter().enumerate().skip(prefix.len()) {
                            if self.stops(out, from) {
                                break;
                            }
                            let part = index.to_string();
                            self.looped(&mut pass, doc, each, item, &part, path, out, depth);
                        }
                    }
                }
                None => {
                    let mut pass = Loop::default();
                    for (index, item) in items.iter().enumerate() {
                        if self.stops(out, from) {
                            break;
                        }
                        let part = index.to_string();
                        self.looped(&mut pass, doc, each, item, &part, path, out, depth);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn contains(
        &self,
        doc: usize,
        keywords: &Map<String, Value>,
        contains: &Value,
        items: &[Value],
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        // `opts.next`: draft-07 reads neither count.
        let counts = self.dialect.counts_contains();
        let min = keywords
            .get("minContains")
            .filter(|_| counts)
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        let max = keywords
            .get("maxContains")
            .filter(|_| counts)
            .and_then(Value::as_f64);
        let message = match max {
            None => format!(
                "must contain at least {} valid item(s)",
                eo_js::number_to_string(min)
            ),
            Some(max) => format!(
                "must contain at least {} and no more than {} valid item(s)",
                eo_js::number_to_string(min),
                eo_js::number_to_string(max)
            ),
        };
        if max.is_none() && min == 0.0 {
            return;
        }
        if max.is_some_and(|max| min > max) {
            self.fault(path, out, message);
            return;
        }
        let len = items.len() as f64;
        if always_valid(self.dialect, contains) {
            if !(len >= min && max.is_none_or(|max| len <= max)) {
                self.fault(path, out, message);
            }
            return;
        }
        let before = out.len();
        let mut valid;
        if max.is_none() && min == 1.0 {
            valid = false;
            let mut pass = Loop::default();
            for (index, item) in items.iter().enumerate() {
                let part = index.to_string();
                if self.looped(&mut pass, doc, contains, item, &part, path, out, depth) {
                    valid = true;
                    break;
                }
            }
        } else {
            valid = min == 0.0;
            if min != 0.0 || (max.is_some() && !items.is_empty()) {
                let mut count = 0.0;
                let mut pass = Loop::default();
                for (index, item) in items.iter().enumerate() {
                    let part = index.to_string();
                    if !self.looped(&mut pass, doc, contains, item, &part, path, out, depth) {
                        continue;
                    }
                    count += 1.0;
                    match max {
                        None => {
                            if count >= min {
                                valid = true;
                                break;
                            }
                        }
                        Some(max) => {
                            if count > max {
                                valid = false;
                                break;
                            }
                            if min == 1.0 || count >= min {
                                valid = true;
                            }
                        }
                    }
                }
            }
        }
        if valid {
            out.truncate(before);
        } else {
            self.fault(path, out, message);
        }
    }

    /// `uniqueItems: true`: the first pair found, as ajv's loops find it — keyed by value where
    /// `items` names only scalar types, compared deeply otherwise.
    fn unique(
        &self,
        keywords: &Map<String, Value>,
        items: &[Value],
        path: &[String],
        out: &mut Vec<Fault>,
    ) {
        if items.len() < 2 {
            return;
        }
        let item_types: Vec<&str> = match keywords.get("items") {
            Some(Value::Object(each)) => {
                let mut types = declared_types(each);
                if !types.contains(&"null") && each.get("nullable") == Some(&Value::Bool(true)) {
                    types.push("null");
                }
                types
            }
            _ => Vec::new(),
        };
        let scalar =
            !item_types.is_empty() && !item_types.iter().any(|t| *t == "object" || *t == "array");
        let pair = if scalar {
            let mut indices: HashMap<String, usize> = HashMap::new();
            let mut found = None;
            for i in (0..items.len()).rev() {
                let item = &items[i];
                if !item_types.iter().any(|kind| is_type(kind, item)) {
                    continue;
                }
                let mut key = match item {
                    Value::String(text) => text.clone(),
                    Value::Number(_) => js_number(item),
                    other => other.to_string(),
                };
                if item_types.len() > 1 && item.is_string() {
                    key.push('_');
                }
                if let Some(j) = indices.get(&key) {
                    found = Some((i, *j));
                    break;
                }
                indices.insert(key, i);
            }
            found
        } else {
            let mut found = None;
            'outer: for i in (0..items.len()).rev() {
                for j in (0..i).rev() {
                    if js_equal(&items[i], &items[j]) {
                        found = Some((i, j));
                        break 'outer;
                    }
                }
            }
            found
        };
        if let Some((i, j)) = pair {
            self.fault(
                path,
                out,
                format!("must NOT have duplicate items (items ## {j} and {i} are identical)"),
            );
        }
    }

    /// Whether ajv's `props` variable is `undefined` where this object's `patternProperties` run
    /// (a failed branch declared it and never set it), so that the first key a pattern matches
    /// throws ([`evaluated`]'s `pattern_props`): `Some(true)` if so, `None` where that is not
    /// followed here — the variable met where ajv compiles without `allErrors`, and a keyword
    /// failing before it may keep `patternProperties` from running at all.
    fn props_unset(
        &self,
        doc: usize,
        schema: &Value,
        keywords: &Map<String, Value>,
        data: &Value,
        depth: usize,
    ) -> Option<bool> {
        if !self.tracks()
            || self.has_thrown()
            || schema_properties(keywords.get("patternProperties")).is_empty()
        {
            return Some(false);
        }
        match self.state(doc, schema, Some(data), depth, false) {
            Ok(evaluated) if self.unknown(evaluated.carried_props) => Some(false),
            Ok(evaluated) => match evaluated.pattern_props {
                Some(_) if self.strict.get() > 0 => None,
                held => Some(held == Some(evaluated::Keys::Undefined)),
            },
            Err(_) => {
                self.unsettled.set(true);
                Some(false)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn object(
        &self,
        doc: usize,
        keywords: &Map<String, Value>,
        data: &Value,
        unset: Option<bool>,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let Some(fields) = data.as_object() else {
            return;
        };
        let count = fields.len() as f64;
        let from = out.len();
        for (keyword, comparison) in [("maxProperties", "more"), ("minProperties", "fewer")] {
            let Some(limit) = keywords.get(keyword).and_then(Value::as_f64) else {
                continue;
            };
            let fails = if keyword == "maxProperties" {
                count > limit
            } else {
                count < limit
            };
            if fails {
                self.fault(
                    path,
                    out,
                    format!(
                        "must NOT have {comparison} than {} properties",
                        js_number(&keywords[keyword])
                    ),
                );
            }
        }
        if let Some(Value::Array(required)) = keywords.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                if !present(fields, name) {
                    out.push(Fault {
                        path: path.clone(),
                        message: format!("must have required property '{name}'"),
                        missing: Some(name.to_owned()),
                    });
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(names) = keywords.get("propertyNames")
            && !always_valid(self.dialect, names)
        {
            for key in js_keys(fields) {
                if self.stops(out, from) {
                    break;
                }
                let name = Value::String(key.to_owned());
                if !self.sub(doc, names, &name, path, out, depth) {
                    self.fault(path, out, "property name must be valid");
                }
            }
        }
        let properties = schema_properties(keywords.get("properties"));
        let patterns = schema_properties(keywords.get("patternProperties"));
        if self.stops(out, from) {
            return;
        }
        if let Some(additional) = keywords.get("additionalProperties")
            && !always_valid(self.dialect, additional)
        {
            let declared = keywords.get("properties").and_then(Value::as_object);
            let mut pass = Loop::default();
            for key in js_keys(fields) {
                if self.stops(out, from) {
                    break;
                }
                let defined = if properties.len() > 8 {
                    declared.is_some_and(|declared| declared.contains_key(key))
                } else {
                    properties.contains(&key)
                };
                if defined
                    || patterns
                        .iter()
                        .any(|source| regex(source).is_some_and(|pattern| self.test(&pattern, key)))
                {
                    continue;
                }
                if additional == &Value::Bool(false) {
                    self.fault(path, out, "must NOT have additional properties");
                } else if additional.is_object() {
                    self.looped(
                        &mut pass,
                        doc,
                        additional,
                        &fields[key],
                        key,
                        path,
                        out,
                        depth,
                    );
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Object(dependencies)) = keywords.get("dependencies") {
            let entries: Vec<(&str, &Value)> = js_keys(dependencies)
                .into_iter()
                .filter(|key| *key != "__proto__")
                .map(|key| (key, &dependencies[key]))
                .collect();
            let (names, schemas): (Vec<_>, Vec<_>) =
                entries.into_iter().partition(|(_, value)| value.is_array());
            self.property_dependencies(&names, fields, path, out);
            self.schema_dependencies(doc, &schemas, data, fields, path, out, depth);
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Object(schemas)) = keywords.get("properties") {
            for name in &properties {
                if self.stops(out, from) {
                    break;
                }
                let schema = &schemas[*name];
                // `data[prop] !== undefined`: a name a plain object inherits is there, a function.
                if !always_valid(self.dialect, schema)
                    && let Some(value) = fields.get(*name).or_else(|| inherited(name))
                {
                    self.child(doc, schema, value, name, path, out, depth);
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Object(schemas)) = keywords.get("patternProperties") {
            for source in &patterns {
                if self.stops(out, from) {
                    break;
                }
                let schema = &schemas[*source];
                let valid = always_valid(self.dialect, schema);
                if valid && unset == Some(false) {
                    continue;
                }
                let Some(pattern) = regex(source) else {
                    continue;
                };
                let mut pass = Loop::default();
                for key in js_keys(fields) {
                    if self.stops(out, from) {
                        break;
                    }
                    if self.test(&pattern, key) {
                        if !valid {
                            self.looped(
                                &mut pass,
                                doc,
                                schema,
                                &fields[key],
                                key,
                                path,
                                out,
                                depth,
                            );
                        }
                        // `props[key] = true` on `undefined`.
                        match unset {
                            Some(false) => {}
                            Some(true) => {
                                self.throw(format!(
                                    "Cannot set properties of undefined (setting '{key}')"
                                ));
                                return;
                            }
                            None => {
                                self.unsettled.set(true);
                                return;
                            }
                        }
                    }
                }
            }
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Object(dependencies)) = keywords.get("dependentRequired") {
            let entries: Vec<(&str, &Value)> = js_keys(dependencies)
                .into_iter()
                .map(|key| (key, &dependencies[key]))
                .collect();
            self.property_dependencies(&entries, fields, path, out);
        }
        if self.stops(out, from) {
            return;
        }
        if let Some(Value::Object(dependencies)) = keywords.get("dependentSchemas") {
            let entries: Vec<(&str, &Value)> = js_keys(dependencies)
                .into_iter()
                .map(|key| (key, &dependencies[key]))
                .collect();
            self.schema_dependencies(doc, &entries, data, fields, path, out, depth);
        }
    }

    /// `validatePropertyDeps`.
    fn property_dependencies(
        &self,
        entries: &[(&str, &Value)],
        fields: &Map<String, Value>,
        path: &[String],
        out: &mut Vec<Fault>,
    ) {
        for (property, names) in entries {
            let names: Vec<&str> = names
                .as_array()
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if names.is_empty() || !present(fields, property) {
                continue;
            }
            let which = if names.len() == 1 {
                "property"
            } else {
                "properties"
            };
            for name in &names {
                if !present(fields, name) {
                    self.fault(
                        path,
                        out,
                        format!(
                            "must have {which} {} when property {property} is present",
                            names.join(", ")
                        ),
                    );
                }
            }
        }
    }

    /// `validateSchemaDeps`.
    #[allow(clippy::too_many_arguments)]
    fn schema_dependencies(
        &self,
        doc: usize,
        entries: &[(&str, &Value)],
        data: &Value,
        fields: &Map<String, Value>,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let from = out.len();
        for (property, schema) in entries {
            if self.stops(out, from) {
                break;
            }
            if !always_valid(self.dialect, schema) && present(fields, property) {
                self.sub(doc, schema, data, path, out, depth);
            }
        }
    }
}

/// `res !== parseInt(res)`, as `multipleOf` asks it: `parseInt` reads the number's string.
fn whole(value: f64) -> bool {
    let text = eo_js::number_to_string(value);
    let trimmed = text.trim_start_matches(['-', '+']);
    let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return false;
    }
    let parsed: f64 = digits.parse().unwrap_or(f64::NAN);
    let parsed = if text.starts_with('-') {
        -parsed
    } else {
        parsed
    };
    parsed == value
}

/// What ajv's code generation reaches, in its order: what it throws, and what is not read here.
struct Walk<'s, 'a> {
    scope: &'s Scope<'a>,
    /// The schemas compiled already, and how.
    compiled: HashSet<(*const Value, usize, Compiling)>,
    /// Each schema's subschemas applied to the same value (`$ref`, `not`, `anyOf`, `oneOf`,
    /// `allOf`, `if`, `then`, `else`, the dependencies' schemas).
    edges: HashMap<*const Value, Vec<*const Value>>,
    visits: usize,
    /// [`compiles`]' question: whether compiling throws, not how a value is read.
    compiling_only: bool,
    /// The schemas whose dynamic reference calls the function it runs in, whichever that is.
    loose: Vec<*const Value>,
    /// Whether the function being compiled is async (`it.schemaEnv.$async`).
    asynchronous: bool,
    /// Whether the next schema walked is a function's top (`topSchemaObjCode`), which
    /// `checkAsyncSchema` does not ask.
    top: bool,
    /// The dynamic anchors' names marked on the root so far (`root.dynamicAnchors[name]`).
    marks: HashSet<String>,
    /// Whether each dynamic reference was compiled with its name marked; `None` once one was
    /// compiled both ways.
    marked: Option<HashMap<(*const Value, &'static str), bool>>,
    /// The `$ref` targets compiled apart whose compile has ended (the root's never has).
    finished: HashSet<(*const Value, usize)>,
    /// For each schema whose `$ref` calls a function compiled apart, whether that function was
    /// still being compiled then; `None` for one compiled both ways (inlined into two functions).
    sites: HashMap<*const Value, Option<bool>>,
}

/// How a schema was compiled: a `$ref` target compiled apart (ajv compiles each once), a
/// `$ref` target inlined (once per function kind and set of names marked, which is all its code
/// can turn on), or a schema with a dynamic anchor compiled into a function of its own
/// (`_getValidate`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Compiling {
    Apart,
    Inline { asynchronous: bool, marks: usize },
    Anchor { marks: usize },
}

impl<'s, 'a> Walk<'s, 'a> {
    /// A walk of `document`, the first of `scope`'s, from its root.
    fn new(scope: &'s Scope<'a>, document: &'a Value, compiling_only: bool) -> Self {
        let mut walk = Walk {
            scope,
            compiled: HashSet::new(),
            edges: HashMap::new(),
            visits: 0,
            compiling_only,
            loose: Vec::new(),
            asynchronous: asynchronous(document),
            top: true,
            marks: HashSet::new(),
            marked: Some(HashMap::new()),
            finished: HashSet::new(),
            sites: HashMap::new(),
        };
        walk.compiled
            .insert((std::ptr::from_ref(document), 0, Compiling::Apart));
        walk
    }

    fn edge(&mut self, from: &Value, to: &Value) {
        self.edges
            .entry(std::ptr::from_ref(from))
            .or_default()
            .push(std::ptr::from_ref(to));
    }

    #[allow(clippy::too_many_lines)]
    fn schema(&mut self, doc: usize, schema: &'a Value) -> Result<(), Compiled> {
        let top = std::mem::take(&mut self.top);
        let d = self.scope.dialect;
        self.visits += 1;
        if self.visits > 20_000 {
            return Err(Compiled::Unknown("a document too large to walk"));
        }
        let Value::Object(keywords) = schema else {
            return Ok(());
        };
        if !has_rules(d, keywords) {
            return Ok(());
        }
        // What ajv tracks of the evaluated properties and items, where it is read: a value is
        // read here only where that tracking is followed (`evaluated.rs`).
        if !self.compiling_only
            && self.scope.tracks()
            && [
                "patternProperties",
                "unevaluatedProperties",
                "unevaluatedItems",
            ]
            .iter()
            .any(|keyword| keywords.contains_key(*keyword))
        {
            self.scope
                .state(doc, schema, None, 0, true)
                .map_err(Compiled::Unknown)?;
        }
        let doc = match &self.scope.ids {
            Some(ids) => ids.enter(doc, schema)?,
            None => doc,
        };
        // `checkAsyncSchema`.
        if !top && !self.asynchronous && keywords.get("$async").is_some_and(ids::truthy) {
            return Err(Compiled::Throws("async schema in sync schema".into()));
        }
        // `getSchemaTypes`.
        let types = declared_types(keywords);
        if types.contains(&"null") {
            if keywords.get("nullable") == Some(&Value::Bool(false)) {
                return Err(Compiled::Throws(
                    "type: null contradicts nullable: false".into(),
                ));
            }
        } else if types.is_empty() && keywords.contains_key("nullable") {
            return Err(Compiled::Throws(
                "\"nullable\" cannot be used without \"type\"".into(),
            ));
        }
        if keywords.contains_key("$ref") && !has_rules_but_ref(d, keywords) {
            return self.reference(doc, schema, &keywords["$ref"]);
        }
        let order = d
            .untyped()
            .iter()
            .chain(&NUMBER)
            .chain(&STRING)
            .chain(d.array())
            .chain(d.object());
        let mut seen: HashSet<&str> = HashSet::new();
        for keyword in order {
            let Some(value) = keywords.get(*keyword) else {
                continue;
            };
            if !seen.insert(keyword) {
                continue;
            }
            match *keyword {
                "id" => {
                    return Err(Compiled::Throws(
                        "NOT SUPPORTED: keyword \"id\", use \"$id\" for schema ID".into(),
                    ));
                }
                "$dynamicAnchor" | "$dynamicRef" | "$recursiveAnchor" | "$recursiveRef" => {
                    self.dynamic(doc, schema, keyword, value, top)?;
                }
                "$ref" => self.reference(doc, schema, value)?,
                "nullable" if !value.is_boolean() => {
                    return Err(Compiled::Throws(
                        "nullable value must be [\"boolean\"]".into(),
                    ));
                }
                "enum" if value.as_array().is_some_and(Vec::is_empty) => {
                    return Err(Compiled::Throws("enum must have non-empty array".into()));
                }
                "not" => {
                    if !always_valid(d, value) {
                        self.edge(schema, value);
                        self.schema(doc, value)?;
                    }
                }
                "anyOf"
                    if d == Dialect::Draft07
                        && value.as_array().is_some_and(|branches| {
                            branches.iter().any(|b| always_valid(d, b))
                        }) => {}
                "anyOf" | "oneOf" | "allOf" => {
                    for branch in value.as_array().into_iter().flatten() {
                        if *keyword != "anyOf" && always_valid(d, branch) {
                            continue;
                        }
                        self.edge(schema, branch);
                        self.schema(doc, branch)?;
                    }
                }
                "if" => {
                    let clause = |name: &str| keywords.get(name).filter(|c| !always_valid(d, c));
                    let (then, otherwise) = (clause("then"), clause("else"));
                    if then.is_some() || otherwise.is_some() {
                        for part in [Some(value), then, otherwise].into_iter().flatten() {
                            self.edge(schema, part);
                            self.schema(doc, part)?;
                        }
                    }
                }
                "pattern" => {
                    if !value
                        .as_str()
                        .is_some_and(|source| self.pattern_compiles(source))
                    {
                        return Err(Compiled::Unknown("a pattern not read here"));
                    }
                }
                "prefixItems" => {
                    for each in value.as_array().into_iter().flatten() {
                        if !always_valid(d, each) {
                            self.schema(doc, each)?;
                        }
                    }
                }
                // A tuple (draft-07 and 2019-09): each of its schemas.
                "items" if d.tuples_in_items() && value.is_array() => {
                    for each in value.as_array().into_iter().flatten() {
                        if !always_valid(d, each) {
                            self.schema(doc, each)?;
                        }
                    }
                }
                "additionalItems" => {
                    if keywords.get("items").is_some_and(Value::is_array)
                        && value.is_object()
                        && !always_valid(d, value)
                    {
                        self.schema(doc, value)?;
                    }
                }
                "items" | "propertyNames" => {
                    if !always_valid(d, value) {
                        self.schema(doc, value)?;
                    }
                }
                "contains" => {
                    let counts = d.counts_contains();
                    let min = keywords
                        .get("minContains")
                        .filter(|_| counts)
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    let max = keywords
                        .get("maxContains")
                        .filter(|_| counts)
                        .and_then(Value::as_f64);
                    let skipped = (max.is_none() && min == 0.0)
                        || max.is_some_and(|max| min > max)
                        || always_valid(d, value);
                    if !skipped {
                        self.schema(doc, value)?;
                    }
                }
                "additionalProperties" => {
                    if !always_valid(d, value) {
                        self.patterns(keywords)?;
                        if value.is_object() {
                            self.schema(doc, value)?;
                        }
                    }
                }
                "dependencies" | "dependentSchemas" => {
                    if let Value::Object(map) = value {
                        for name in js_keys(map) {
                            let dependency = &map[name];
                            if (*keyword == "dependencies" && name == "__proto__")
                                || dependency.is_array()
                                || always_valid(d, dependency)
                            {
                                continue;
                            }
                            self.edge(schema, dependency);
                            self.schema(doc, dependency)?;
                        }
                    }
                }
                "properties" => {
                    for name in schema_properties(Some(value)) {
                        let property = &value[name];
                        if always_valid(d, property) {
                            continue;
                        }
                        self.schema(doc, property)?;
                    }
                }
                "patternProperties" => {
                    self.patterns(keywords)?;
                    for name in schema_properties(Some(value)) {
                        let property = &value[name];
                        if !always_valid(d, property) {
                            self.schema(doc, property)?;
                        }
                    }
                }
                "unevaluatedProperties" | "unevaluatedItems" if !always_valid(d, value) => {
                    self.schema(doc, value)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// `usePattern` for each of `patternProperties`' names.
    fn patterns(&mut self, keywords: &Map<String, Value>) -> Result<(), Compiled> {
        for source in schema_properties(keywords.get("patternProperties")) {
            if !self.pattern_compiles(source) {
                return Err(Compiled::Unknown("a pattern not read here"));
            }
        }
        Ok(())
    }

    /// Whether the pattern is one this reads, or, for [`compiles`], one JavaScript compiles.
    fn pattern_compiles(&self, source: &str) -> bool {
        regex(source).is_some() || (self.compiling_only && pattern::compiles(source))
    }

    fn reference(&mut self, doc: usize, from: &Value, reference: &Value) -> Result<(), Compiled> {
        let Some(reference) = reference.as_str() else {
            return Err(Compiled::Unknown("a $ref that is not a string"));
        };
        if let Some(ids) = &self.scope.ids {
            return match ids.reference(doc, reference) {
                Ok(Some((target, schema))) => self.call(from, target, schema),
                // `MissingRefError`, from the base the referring schema is compiled with.
                Ok(None) => Err(Compiled::Throws(format!(
                    "can't resolve reference {reference} from id {}",
                    ids.base(doc)
                ))),
                Err(Compiled::Unknown(ids::META_REFERENCE)) => {
                    match meta_target(self.scope.dialect, &ids.resolved(doc, reference)?) {
                        // ajv's function for the meta-schema, compiled as the instance was made;
                        // it shares `dynamicAnchors` with the document's.
                        MetaTarget::Document(_)
                            if dynamic::uses_dynamic(
                                self.scope.dialect,
                                self.scope.documents[0].1,
                            ) =>
                        {
                            Err(Compiled::Unknown(
                                "a reference to a meta-schema beside dynamic keywords",
                            ))
                        }
                        MetaTarget::Document(_) | MetaTarget::Pointer(..) => Ok(()),
                        MetaTarget::Unregistered | MetaTarget::Missing => {
                            Err(Compiled::Throws(format!(
                                "can't resolve reference {reference} from id {}",
                                ids.base(doc)
                            )))
                        }
                        MetaTarget::Fragment => {
                            Err(Compiled::Unknown("a reference into a meta-schema"))
                        }
                    }
                }
                Err(stop) => Err(stop),
            };
        }
        let plain = reference.starts_with('#')
            && reference[1..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.~$/-".contains(c));
        if elsewhere(reference) {
            // Nothing outside the document is registered but the meta-schemas.
            return Err(Compiled::Throws(format!(
                "can't resolve reference {reference} from id #"
            )));
        }
        if !plain || (reference.len() > 1 && !reference[1..].starts_with('/')) {
            return Err(Compiled::Unknown(
                "a $ref that is not a pointer into the document",
            ));
        }
        match self.scope.resolve(doc, reference) {
            // `callRootRef`: the root's function, whatever the root holds.
            Pointed::Found(target, schema) if reference == "#" || reference == "#/" => {
                self.call(from, target, schema)
            }
            Pointed::Found(target, schema) => {
                let (target, schema) = self.scope.followed(target, schema)?;
                self.call(from, target, schema)
            }
            Pointed::Missing => Err(Compiled::Throws(format!(
                "can't resolve reference {reference} from id #"
            ))),
            Pointed::Meta(_) | Pointed::MetaPointer(..) | Pointed::Unread => {
                Err(Compiled::Unknown("a $ref this does not follow"))
            }
        }
    }

    /// A `$ref` to `schema`, found: inlined where it holds no reference keyword (`inlineRef`),
    /// and compiled into a function of its own otherwise, async where its `$async` is truthy and
    /// not to be called from a synchronous one (`callRef`; `callRootRef` asks the same of the
    /// root, from any function but the root's own).
    fn call(&mut self, from: &Value, target: usize, schema: &'a Value) -> Result<(), Compiled> {
        self.edge(from, schema);
        let at = std::ptr::from_ref(schema);
        if !evaluated::has_ref(schema) {
            let inline = Compiling::Inline {
                asynchronous: self.asynchronous,
                marks: self.marks.len(),
            };
            if self.compiled.insert((at, target, inline)) {
                self.schema(target, schema)?;
            }
            return Ok(());
        }
        let own = schema.get("$async").is_some_and(ids::truthy);
        let in_progress = self.compiled.contains(&(at, target, Compiling::Apart))
            && !self.finished.contains(&(at, target));
        self.sites
            .entry(std::ptr::from_ref(from))
            .and_modify(|seen| {
                if *seen != Some(in_progress) {
                    *seen = None;
                }
            })
            .or_insert(Some(in_progress));
        if self.compiled.insert((at, target, Compiling::Apart)) {
            let caller = std::mem::replace(&mut self.asynchronous, own);
            self.top = true;
            let compiled = self.schema(target, schema);
            self.asynchronous = caller;
            compiled?;
            self.finished.insert((at, target));
        }
        if own && !self.asynchronous {
            return Err(Compiled::Throws(
                "async schema referenced by sync schema".into(),
            ));
        }
        Ok(())
    }

    /// Whether some schema reaches itself through subschemas applied to the same value.
    fn returns_to_itself(&self) -> bool {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Open,
            Done,
        }
        fn visit(
            node: *const Value,
            edges: &HashMap<*const Value, Vec<*const Value>>,
            marks: &mut HashMap<*const Value, Mark>,
        ) -> bool {
            match marks.get(&node) {
                Some(Mark::Open) => return true,
                Some(Mark::Done) => return false,
                None => {}
            }
            marks.insert(node, Mark::Open);
            for next in edges.get(&node).into_iter().flatten() {
                if visit(*next, edges, marks) {
                    return true;
                }
            }
            marks.insert(node, Mark::Done);
            false
        }
        let mut marks = HashMap::new();
        self.edges
            .keys()
            .any(|node| visit(*node, &self.edges, &mut marks))
    }
}

/// Whether `schema`'s code, on the value it is applied to, may declare a variable for what it
/// evaluated: a branch merged (`resultToName`), `patternProperties`, a reference.
fn declares(schema: &Value) -> bool {
    let Value::Object(keywords) = schema else {
        return false;
    };
    keywords
        .iter()
        .any(|(keyword, value)| match keyword.as_str() {
            "anyOf" | "oneOf" | "if" | "dependentSchemas" | "dependencies"
            | "patternProperties" | "$ref" | "$dynamicRef" | "$recursiveRef" => true,
            "allOf" => value.as_array().is_some_and(|all| all.iter().any(declares)),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errors(document: Value, data: Value) -> Vec<(String, String)> {
        assert_eq!(compile(&document), Compiled::Compiles, "{document}");
        parse(&document, &data)
            .expect("no throw")
            .expect("settled")
            .into_iter()
            .map(|issue| {
                (
                    issue
                        .path
                        .iter()
                        .map(|part| part.as_str().unwrap_or_default().to_owned())
                        .collect::<Vec<_>>()
                        .join("."),
                    issue.message,
                )
            })
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(path, message)| ((*path).to_owned(), (*message).to_owned()))
            .collect()
    }

    #[test]
    fn keywords_are_checked_by_group_as_ajv_compiles_them() {
        assert_eq!(
            errors(json!({ "type": "string", "enum": ["a"] }), json!(3)),
            pairs(&[
                ("", "must be string"),
                ("", "must be equal to one of the allowed values")
            ])
        );
        assert_eq!(
            errors(json!({ "type": "string", "minLength": 1 }), json!(3)),
            pairs(&[("", "must be string")])
        );
        assert_eq!(
            errors(
                json!({ "type": "object", "properties": { "a": { "type": "string" }, "b": { "type": "integer", "minimum": 0 } }, "required": ["a", "b", "c"], "additionalProperties": false }),
                json!({ "a": 1, "b": -1.5, "d": 2 })
            ),
            pairs(&[
                ("c", "must have required property 'c'"),
                ("", "must NOT have additional properties"),
                ("a", "must be string"),
                ("b", "must be integer"),
                ("b", "must be >= 0"),
            ])
        );
        assert_eq!(
            errors(
                json!({ "anyOf": [{ "type": "object", "properties": { "t": { "type": "string", "const": "x" } }, "required": ["t"] }, { "type": "object", "properties": { "t": { "type": "string", "const": "y" } }, "required": ["t"] }] }),
                json!({ "t": "z" })
            ),
            pairs(&[
                ("t", "must be equal to constant"),
                ("t", "must be equal to constant"),
                ("", "must match a schema in anyOf"),
            ])
        );
        assert_eq!(
            errors(
                json!({ "type": ["string", "null"], "minLength": 2 }),
                json!(3)
            ),
            pairs(&[("", "must be string,null")])
        );
        assert_eq!(
            errors(
                json!({ "type": "array", "minItems": 1, "items": { "type": "string", "pattern": "^\\S+$" } }),
                json!(["a b", 3])
            ),
            pairs(&[
                ("0", "must match pattern \"^\\S+$\""),
                ("1", "must be string")
            ])
        );
    }

    #[test]
    fn strings_are_measured_in_code_points() {
        assert!(errors(json!({ "type": "string", "maxLength": 1 }), json!("😀")).is_empty());
        assert_eq!(
            errors(json!({ "type": "string", "minLength": 2 }), json!("😀")),
            pairs(&[("", "must NOT have fewer than 2 characters")])
        );
    }

    #[test]
    fn a_document_that_is_not_json_schema_is_refused_in_ajvs_words() {
        assert_eq!(
            compile(&json!({ "type": "strin" })),
            Compiled::Throws("schema is invalid: data/type must be equal to one of the allowed values, data/type must be array, data/type must match a schema in anyOf".into())
        );
        assert_eq!(
            compile(&json!({ "required": ["a", "a"] })),
            Compiled::Throws("schema is invalid: data/required must NOT have duplicate items (items ## 1 and 0 are identical)".into())
        );
        assert_eq!(
            compile(&json!({ "enum": [] })),
            Compiled::Throws("enum must have non-empty array".into())
        );
        assert_eq!(
            compile(&json!({ "$ref": "#/$defs/nothing" })),
            Compiled::Throws("can't resolve reference #/$defs/nothing from id #".into())
        );
        assert!(matches!(
            compile(&json!({ "$schema": "urn:other" })),
            Compiled::Throws(message) if message.starts_with("This JSON Schema document declares the dialect \"urn:other\"")
        ));
    }

    #[test]
    fn pattern_properties_after_a_failed_branch_throws_as_ajv_does() {
        let document = json!({
            "anyOf": [{ "required": ["a"], "properties": { "a": {} } }, { "required": ["b"] }],
            "patternProperties": { "^c": { "type": "string" }, "^c2": false },
        });
        assert_eq!(compile(&document), Compiled::Compiles);
        assert_eq!(
            parse(&document, &json!({ "b": 1, "c2": 2, "c": 1 })),
            Err("Cannot set properties of undefined (setting 'c2')".to_owned())
        );
        // The branch that passed set the variable; no key matched; draft-07 tracks nothing.
        assert!(matches!(
            parse(&document, &json!({ "a": 1, "c": 1 })),
            Ok(Some(_))
        ));
        assert!(matches!(
            parse(&document, &json!({ "b": 1, "d": 1 })),
            Ok(Some(_))
        ));
        let mut draft = document.clone();
        draft["$schema"] = json!("http://json-schema.org/draft-07/schema#");
        assert!(matches!(
            parse(&draft, &json!({ "b": 1, "c": 1 })),
            Ok(Some(_))
        ));
        // Under `not`, compiled without `allErrors`, it is the backend's.
        let negated = json!({ "not": document });
        assert_eq!(parse(&negated, &json!({ "b": 1, "c": 1 })), Ok(None));
    }

    #[test]
    fn a_recursion_inside_not_after_a_failure_is_never_reached() {
        // Inside `not`, ajv stops at `a`, which fails, and never runs `c`, whose reference
        // would call `a`'s function on the same value without end: `not` passes.
        let document = json!({
            "not": {
                "properties": {
                    "a": { "$dynamicAnchor": "k", "$dynamicRef": "#m" },
                    "c": { "$dynamicRef": "#k" },
                },
            },
        });
        assert_eq!(
            parse(&document, &json!({ "a": [], "c": true })),
            Ok(Some(Vec::new()))
        );
        // Where `a` never ran, `k` is not set, and `c` calls the root, which ends.
        assert_eq!(
            parse(&document, &json!({ "c": true })),
            Ok(Some(Vec::new()))
        );
    }

    #[test]
    fn a_variable_a_loop_carries_from_an_earlier_item_holds_what_that_item_left() {
        // ajv declares the branch's names with `var` in `if (valid)`: on the second item, where
        // the branch fails, the variable still holds the first item's names, and ajv lets `a`
        // pass as evaluated.
        let document = json!({
            "items": {
                "anyOf": [{ "properties": { "a": { "type": "string" } }, "required": ["a"] }, true],
                "unevaluatedProperties": false,
            },
        });
        let first = parse(&document, &json!([{ "a": 1 }])).expect("no throw");
        assert_eq!(first.map(|issues| issues.len()), Some(1));
        assert_eq!(
            parse(&document, &json!([{ "a": "s" }, { "a": 1 }])),
            Ok(Some(Vec::new()))
        );
        // A context below the loop's item, and an array of arrays: the variable is the code's,
        // whichever value or loop pass ran it last.
        let paths = |document: &Value, value: Value| {
            parse(document, &value).expect("no throw").map(|issues| {
                issues
                    .into_iter()
                    .map(|issue| issue.path)
                    .collect::<Vec<_>>()
            })
        };
        let below = json!({ "items": { "properties": { "x": document["items"].clone() } } });
        assert_eq!(
            paths(&below, json!([{ "x": { "a": 1 } }])),
            Some(vec![vec![json!("0"), json!("x")]])
        );
        assert_eq!(
            paths(
                &below,
                json!([{ "x": { "a": "s" } }, {}, { "x": { "a": 1 } }])
            ),
            Some(vec![])
        );
        let grid = json!({ "items": { "items": document["items"].clone() } });
        assert_eq!(
            paths(&grid, json!([[{ "a": "s" }], [{ "a": 1 }]])),
            Some(vec![])
        );
        assert_eq!(
            paths(&grid, json!([[{ "a": 1 }], [{ "a": "s" }, { "a": 1 }]])),
            Some(vec![vec![json!("0"), json!("0")]])
        );
        // Each call of a function compiled apart starts its variables afresh.
        let mut item = document["items"].clone();
        item["$ref"] = json!("#/$defs/leaf");
        let apart =
            json!({ "$defs": { "item": item, "leaf": {} }, "items": { "$ref": "#/$defs/item" } });
        let second = parse(&apart, &json!([{ "a": "s" }, { "a": 1 }])).expect("no throw");
        let paths = second.map(|issues| issues.into_iter().map(|issue| issue.path).collect());
        assert_eq!(paths, Some(vec![vec![json!("1")]]));
    }

    #[test]
    fn a_property_a_plain_object_inherits_is_its_method() {
        let document = json!({ "properties": {
            "toString": { "type": "string" },
            "constructor": { "enum": [null] },
            "valueOf": { "not": { "type": "null" } },
            "__proto__": false,
        } });
        assert_eq!(
            errors(document.clone(), json!({})),
            vec![
                ("toString".to_owned(), "must be string".to_owned()),
                (
                    "constructor".to_owned(),
                    "must be equal to one of the allowed values".to_owned()
                ),
            ]
        );
        assert_eq!(
            errors(
                document,
                json!({ "toString": "a", "constructor": null, "valueOf": 1 })
            ),
            Vec::<(String, String)>::new()
        );
    }

    #[test]
    fn a_document_outside_what_is_read_here_is_not_vouched_for() {
        assert!(!vouches(&json!({ "type": "string", "pattern": "\\p{L}" })));
        assert!(!vouches(
            &json!({ "$schema": "http://json-schema.org/draft-07/schema#", "$id": "https://example.com/s", "properties": { "a": { "$ref": "b.json?x=1" } } })
        ));
        assert!(vouches(
            &json!({ "$schema": "http://json-schema.org/draft-07/schema#", "$id": "https://example.com/s" })
        ));
        assert!(vouches(
            &json!({ "$schema": "http://json-schema.org/draft-07/schema#", "items": [{ "type": "string" }], "additionalItems": false })
        ));
        assert!(!vouches(
            &json!({ "$defs": { "a": { "$ref": "#/$defs/a" } }, "$ref": "#/$defs/a", "type": "object" })
        ));
        assert!(vouches(&json!({ "type": "string", "format": "email" })));
        assert!(vouches(
            &json!({ "type": "object", "x-eo-criteria": true, "default": {} })
        ));
        assert!(vouches(
            &json!({ "$defs": { "node": { "type": "object", "properties": { "next": { "$ref": "#/$defs/node" } } } }, "$ref": "#/$defs/node" })
        ));
    }
}
