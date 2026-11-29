//! The Rust port of `packages/core/src/schemas/specShape.ts`: what an item type's structured
//! fields are, as data (KAN-147).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), spreads and
//! assignments keep JS property order, and `in`, `Object.entries` and `.includes` throw where
//! V8 throws. `specIssues` validates with ajv 8 (`jsonSchemaOutputSchema` from
//! `outputSchema.ts`), so this file carries the part of ajv it uses: the dialect's
//! meta-schema check (ajv's own meta-schemas, in `meta/`), then validation with `allErrors`
//! and `strict: false`, keyword groups in ajv's order and ajv's messages. Keywords outside
//! that part (`if`, `contains`, `patternProperties`, `dependencies`, tuple `items`,
//! `unevaluated*`, non-local `$ref`) are refused with an error rather than misread.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string};
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

const CRITERIA_KEYWORD: &str = "x-eo-criteria";
const CRITERIA_OFFER_KEYWORD: &str = "x-eo-criteria-offer";
const ADDED_FIELD_KEYWORD: &str = "x-eo-added";
const EO_KEYWORDS: [&str; 3] = [
    CRITERIA_KEYWORD,
    CRITERIA_OFFER_KEYWORD,
    ADDED_FIELD_KEYWORD,
];
const SYSTEM_SPEC_FIELDS: [&str; 1] = ["touches"];
const STRUCTURAL_KEYWORDS: [&str; 2] = ["type", "items"];
// recorded-literal: the constant JSON_SCHEMA_DIALECT from @eo/core
const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// `DIALECTS` in `outputSchema.ts`, and ajv's meta-schemas for each (root first).
const DIALECTS: [&str; 3] = [
    JSON_SCHEMA_DIALECT,
    "https://json-schema.org/draft/2019-09/schema",
    "http://json-schema.org/draft-07/schema",
];
const META: [&[&str]; 3] = [
    &[
        include_str!("../meta/2020/schema.json"),
        include_str!("../meta/2020/meta/core.json"),
        include_str!("../meta/2020/meta/applicator.json"),
        include_str!("../meta/2020/meta/unevaluated.json"),
        include_str!("../meta/2020/meta/validation.json"),
        include_str!("../meta/2020/meta/meta-data.json"),
        include_str!("../meta/2020/meta/format-annotation.json"),
        include_str!("../meta/2020/meta/content.json"),
    ],
    &[
        include_str!("../meta/2019/schema.json"),
        include_str!("../meta/2019/meta/core.json"),
        include_str!("../meta/2019/meta/applicator.json"),
        include_str!("../meta/2019/meta/validation.json"),
        include_str!("../meta/2019/meta/meta-data.json"),
        include_str!("../meta/2019/meta/format.json"),
        include_str!("../meta/2019/meta/content.json"),
    ],
    &[include_str!("../meta/draft-07.json")],
];

/// The keywords ajv has code for (`RULES.all`): a schema with none of them is always valid.
const RULES: [&str; 48] = [
    "$comment",
    "id",
    "$ref",
    "$dynamicAnchor",
    "$dynamicRef",
    "$recursiveAnchor",
    "$recursiveRef",
    "maximum",
    "minimum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "multipleOf",
    "maxLength",
    "minLength",
    "pattern",
    "maxProperties",
    "minProperties",
    "required",
    "maxItems",
    "minItems",
    "uniqueItems",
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
    "propertyNames",
    "additionalProperties",
    "dependencies",
    "properties",
    "patternProperties",
    "prefixItems",
    "items",
    "additionalItems",
    "contains",
    "format",
    "dependentRequired",
    "dependentSchemas",
    "maxContains",
    "minContains",
    "unevaluatedProperties",
    "unevaluatedItems",
];
/// Keywords ajv knows that this port does not carry, per dialect: refused, never ignored.
const UNSUPPORTED: [&str; 4] = ["if", "dependencies", "patternProperties", "contains"];
const UNSUPPORTED_NEXT: [&str; 6] = [
    "$dynamicRef",
    "$recursiveRef",
    "dependentRequired",
    "dependentSchemas",
    "unevaluatedProperties",
    "unevaluatedItems",
];
/// ajv's typed keyword groups, in `RULES.rules` order, each in rule order.
const GROUPS: [(&str, &[&str]); 4] = [
    (
        "number",
        &[
            "maximum",
            "minimum",
            "exclusiveMaximum",
            "exclusiveMinimum",
            "multipleOf",
            "format",
        ],
    ),
    ("string", &["maxLength", "minLength", "pattern", "format"]),
    ("array", &["maxItems", "minItems", "items", "uniqueItems"]),
    (
        "object",
        &[
            "maxProperties",
            "minProperties",
            "required",
            "propertyNames",
            "additionalProperties",
            "properties",
        ],
    ),
];
/// What a property read finds on any plain object through its prototype.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

// ---- JS helpers ----------------------------------------------------------------------------

fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object, in JS property order.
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

/// `{ ...value }`: own enumerable properties, a string's code units, nothing of a primitive.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| {
                let s = String::from_utf16(&[*unit])
                    .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
                (i.to_string(), s)
            })
            .collect(),
        _ => Map::new(),
    }
}

/// `Object.entries(value)`.
fn object_entries(value: &Js<'_>) -> Result<Map<String, Value>, String> {
    if value.is_nullish() {
        return Err("TypeError: Cannot convert undefined or null to object".into());
    }
    Ok(spread(value))
}

/// `key in value`.
fn has_in(value: &Js<'_>, key: &str) -> Result<bool, String> {
    match value.kind() {
        Kind::Object(o) => Ok(o.contains_key(key)),
        Kind::Array(a) => Ok(key == "length" || key.parse::<usize>().is_ok_and(|i| i < a.len())),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for '{key}' in {}",
            value.to_js_string()
        )),
    }
}

// ---- the readers ---------------------------------------------------------------------------

fn field_label_of(name: &str) -> String {
    let mut words = String::with_capacity(name.len());
    let mut joined = false;
    for c in name.chars() {
        let dash = c == '_' || c == '-';
        if !dash {
            words.push(c);
        } else if !joined {
            words.push(' ');
        }
        joined = dash;
    }
    let words = words.trim_matches(is_js_whitespace);
    let mut chars = words.chars();
    match chars.next() {
        // `charAt(0)` of an astral character is half a pair, which `toUpperCase` leaves be.
        Some(c) if u32::from(c) > 0xFFFF => words.to_owned(),
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Port of `fieldLabel` (`packages/core/src/schemas/specShape.ts:193`).
pub fn field_label(name: String) -> Result<String, String> {
    Ok(field_label_of(&name))
}

/// `shape.required.includes(name)`: an array's members, or a string's substrings.
fn includes(list: &Js<'_>, name: &str) -> Result<bool, String> {
    list.get("includes")?;
    match list.kind() {
        Kind::Array(a) => Ok(a.iter().any(|v| Js::of(v).is_str(name))),
        Kind::String(u) => {
            let n: Vec<u16> = name.encode_utf16().collect();
            Ok(n.is_empty() || u.windows(n.len()).any(|w| w == n.as_slice()))
        }
        _ => Err("TypeError: shape.required.includes is not a function".into()),
    }
}

fn fields_of(shape: &Js<'_>) -> Result<Vec<Value>, String> {
    let mut fields = Vec::new();
    for (name, property) in object_entries(&shape.get("properties")?)? {
        let property = Js::of(&property);
        let label = field_label_of(&name);
        let title = property.get("title")?;
        let phrase = if title.is_nullish() {
            Value::from(label.to_lowercase())
        } else {
            title.to_value()
        };
        let kind = property.get("type")?;
        let kind = if kind.is_str("array") {
            json!("string list")
        } else {
            kind.to_value()
        };
        let required = includes(&shape.get("required")?, &name)?;
        let mut field = Map::new();
        field.insert("name".into(), Value::from(name));
        field.insert("label".into(), Value::from(label));
        field.insert("phrase".into(), phrase);
        field.insert("kind".into(), kind);
        field.insert("required".into(), Value::from(required));
        let values = property.get("enum")?;
        if values.truthy() {
            field.insert("values".into(), values.to_value());
        }
        let description = property.get("description")?;
        if !description.is_undefined() {
            field.insert("description".into(), description.to_value());
        }
        for (key, keyword) in [
            ("criteria", CRITERIA_KEYWORD),
            ("offer", CRITERIA_OFFER_KEYWORD),
            ("added", ADDED_FIELD_KEYWORD),
        ] {
            let flag = property.get(keyword)?;
            field.insert(
                key.into(),
                Value::from(matches!(flag.kind(), Kind::Bool(true))),
            );
        }
        fields.push(Value::Object(field));
    }
    Ok(fields)
}

/// Port of `specFields` (`packages/core/src/schemas/specShape.ts:205`).
pub fn spec_fields(shape: Value) -> Result<Vec<Value>, String> {
    fields_of(&Js::of(&shape))
}

fn field_where(shape: &Value, flag: &str) -> Result<Option<Value>, String> {
    Ok(fields_of(&Js::of(shape))?
        .into_iter()
        .find(|f| f[flag] == Value::Bool(true)))
}

/// Port of `criteriaField` (`packages/core/src/schemas/specShape.ts:224`).
pub fn criteria_field(shape: Value) -> Result<Option<Value>, String> {
    field_where(&shape, "criteria")
}

/// Port of `criteriaOfferField` (`packages/core/src/schemas/specShape.ts:229`).
pub fn criteria_offer_field(shape: Value) -> Result<Option<Value>, String> {
    field_where(&shape, "offer")
}

/// Port of `withoutEoKeywords` (`packages/core/src/schemas/specShape.ts:243`).
pub fn without_eo_keywords(property: Value) -> Result<Value, String> {
    let mut copy = spread(&Js::of(&property));
    for keyword in EO_KEYWORDS {
        copy.shift_remove(keyword);
    }
    Ok(Value::Object(copy))
}

fn owned_part(shape: &Js<'_>, spec: &Js<'_>) -> Result<Map<String, Value>, String> {
    let mut owned = spread(spec);
    let properties = shape.get("properties")?;
    for name in SYSTEM_SPEC_FIELDS {
        if !has_in(&properties, name)? {
            owned.shift_remove(name);
        }
    }
    Ok(owned)
}

fn issues_of(shape: &Js<'_>, spec: &Js<'_>) -> Result<Vec<Issue>, String> {
    let (dialect, document) = compile(shape)?;
    let owned = Value::Object(owned_part(shape, spec)?);
    let engine = Engine {
        docs: vec![("", document)],
        dialect,
        meta: false,
        depth: Default::default(),
    };
    let mut issues = Vec::new();
    engine.validate(0, document, D::V(&owned), &mut Vec::new(), &mut issues)?;
    Ok(issues)
}

/// Port of `specIssues` (`packages/core/src/schemas/specShape.ts:280`).
pub fn spec_issues(shape: Value, spec: Option<Value>) -> Result<Vec<Value>, String> {
    let issues = issues_of(&Js::of(&shape), &Js::opt(spec.as_ref()))?;
    Ok(issues
        .into_iter()
        .map(|issue| {
            let mut path = issue.path;
            path.extend(issue.missing);
            json!({ "path": path, "message": issue.message })
        })
        .collect())
}

/// Port of `typeOwnedSpec` (`packages/core/src/schemas/specShape.ts:319`).
pub fn type_owned_spec(shape: Value, spec: Option<Value>) -> Result<Value, String> {
    Ok(Value::Object(owned_part(
        &Js::of(&shape),
        &Js::opt(spec.as_ref()),
    )?))
}

/// Port of `withShapeDefaults` (`packages/core/src/schemas/specShape.ts:341`).
pub fn with_shape_defaults(shape: Value, spec: Value) -> Result<Value, String> {
    let mut filled = spread(&Js::of(&spec));
    for (name, property) in object_entries(&Js::of(&shape).get("properties")?)? {
        let fallback = Js::of(&property).get("default")?.to_value();
        let fallback = Js::owned(fallback);
        if !fallback.is_undefined() && matches!(member(&filled, &name).kind(), K::Undef) {
            define(&mut filled, name, fallback.to_value());
        }
    }
    Ok(Value::Object(filled))
}

/// Port of `missingSpecFields` (`packages/core/src/schemas/specShape.ts:359`).
pub fn missing_spec_fields(shape: Value, spec: Option<Value>) -> Result<Vec<Value>, String> {
    let shape = Js::of(&shape);
    let issues = issues_of(&shape, &Js::opt(spec.as_ref()))?;
    if issues.is_empty() {
        return Ok(Vec::new());
    }
    let named: Vec<String> = issues
        .into_iter()
        .map(|issue| {
            issue
                .path
                .into_iter()
                .chain(issue.missing)
                .next()
                .unwrap_or_default()
        })
        .collect();
    Ok(fields_of(&shape)?
        .into_iter()
        .filter(|field| {
            field["name"]
                .as_str()
                .is_some_and(|n| named.iter().any(|m| m == n))
        })
        .collect())
}

/// Port of `narrowEnvelopeField` (`packages/core/src/schemas/specShape.ts:397`).
pub fn narrow_envelope_field(envelope: Value, declared: Value) -> Result<Value, String> {
    let envelope = Js::of(&envelope);
    let mut merged = spread(&envelope);
    for (key, value) in spread(&Js::of(&declared)) {
        define(&mut merged, key, value);
    }
    for keyword in STRUCTURAL_KEYWORDS {
        if has_in(&envelope, keyword)? {
            define(
                &mut merged,
                keyword.into(),
                envelope.get(keyword)?.to_value(),
            );
        } else {
            merged.shift_remove(keyword);
        }
    }
    Ok(Value::Object(merged))
}

// ---- jsonSchemaOutputSchema: ajv's compile ---------------------------------------------------

/// One error ajv reports: the instance path's segments, the message, and the property a
/// `required` error names (which `issueFromAjv` appends to the path).
struct Issue {
    path: Vec<String>,
    message: String,
    missing: Option<String>,
}

fn dialect_docs(dialect: usize) -> &'static [(String, Value)] {
    static DOCS: [OnceLock<Vec<(String, Value)>>; 3] = [const { OnceLock::new() }; 3];
    DOCS[dialect].get_or_init(|| {
        META[dialect]
            .iter()
            .map(|text| {
                let doc: Value = serde_json::from_str(text).unwrap_or(Value::Null);
                let id = doc["$id"]
                    .as_str()
                    .unwrap_or("")
                    .trim_end_matches('#')
                    .to_owned();
                (id, doc)
            })
            .collect()
    })
}

/// `validatorFor` and `ajv.compile`: the dialect, or the error ajv (or EO) throws.
fn compile<'a>(shape: &'a Js<'_>) -> Result<(usize, &'a Value), String> {
    let declared = match shape.kind() {
        Kind::Bool(_) => JSON_SCHEMA_DIALECT.to_owned(),
        _ => shape
            .get("$schema")?
            .as_string()
            .unwrap_or_else(|| JSON_SCHEMA_DIALECT.into()),
    };
    let key = declared.strip_suffix('#').unwrap_or(&declared);
    let dialect = DIALECTS.iter().position(|d| *d == key).ok_or_else(|| {
        format!(
            "This JSON Schema document declares the dialect \"{declared}\", which EO cannot read. Supported: {}.",
            DIALECTS.join(", ")
        )
    })?;
    let document = match (shape.kind(), shape.input_json()) {
        (Kind::Object(_) | Kind::Array(_) | Kind::Bool(_), Some(document)) => document,
        _ => return Err("schema must be object or boolean".into()),
    };
    if let Value::Object(o) = document {
        let id = Js::opt(o.get("$id"));
        if id.truthy() && id.as_string().is_none() {
            return Err("TypeError: id.replace is not a function".into());
        }
        if kw(o, "$schema").is_some_and(|s| !s.is_string()) {
            return Err("$schema must be a string".into());
        }
    }
    // `validateSchema`: the document against its dialect's meta-schema.
    let docs = dialect_docs(dialect);
    let meta = Engine {
        docs: docs.iter().map(|(id, doc)| (id.as_str(), doc)).collect(),
        dialect,
        meta: true,
        depth: Default::default(),
    };
    let mut errors = Vec::new();
    meta.validate(0, &docs[0].1, D::V(document), &mut Vec::new(), &mut errors)?;
    if !errors.is_empty() {
        let text: Vec<String> = errors
            .iter()
            .map(|e| format!("data{} {}", pointer(&e.path), e.message))
            .collect();
        return Err(format!("schema is invalid: {}", text.join(", ")));
    }
    let user = Engine {
        docs: vec![("", document)],
        dialect,
        meta: false,
        depth: Default::default(),
    };
    user.check(document, &mut Vec::new())?;
    Ok((dialect, document))
}

fn pointer(path: &[String]) -> String {
    path.iter()
        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
        .collect()
}

// ---- ajv's validation --------------------------------------------------------------------------

/// A value being validated: JSON, absent, or a function found on `Object.prototype`.
#[derive(Clone, Copy)]
enum D<'d> {
    V(&'d Value),
    Undef,
    Func,
}

enum K<'d> {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u16>),
    Arr(&'d [Value]),
    Obj(&'d Map<String, Value>),
    Func,
}

impl<'d> D<'d> {
    fn kind(self) -> K<'d> {
        let v = match self {
            D::V(v) => v,
            D::Undef => return K::Undef,
            D::Func => return K::Func,
        };
        match v {
            Value::Null => K::Null,
            Value::Bool(b) => K::Bool(*b),
            Value::Number(n) => K::Num(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => K::Str(s.encode_utf16().collect()),
            Value::Array(a) => K::Arr(a),
            Value::Object(o) => match Js::of(v).kind() {
                Kind::Undefined => K::Undef,
                Kind::Number(n) => K::Num(n),
                Kind::String(u) => K::Str(u),
                _ => K::Obj(o),
            },
        }
    }
}

/// `data[name]` on a plain object, the prototype included.
fn member<'d>(object: &'d Map<String, Value>, name: &str) -> D<'d> {
    match object.get(name) {
        Some(v) => D::V(v),
        None if OBJECT_PROTOTYPE.contains(&name) => D::Func,
        None => D::Undef,
    }
}

/// A keyword's value, `undefined` read as absent.
fn kw<'s>(o: &'s Map<String, Value>, name: &str) -> Option<&'s Value> {
    o.get(name).filter(|v| !Js::of(v).is_undefined())
}

fn limit(v: &Value) -> f64 {
    Js::of(v).to_number()
}

fn is_type(t: &str, k: &K<'_>) -> bool {
    match (t, k) {
        ("null", K::Null) | ("boolean", K::Bool(_)) | ("string", K::Str(_)) => true,
        ("array", K::Arr(_)) | ("object", K::Obj(_)) | ("number", K::Num(_)) => true,
        // `!(data % 1) && !isNaN(data)`, which an infinity passes.
        ("integer", K::Num(n)) => !n.is_nan() && (n.is_infinite() || n % 1.0 == 0.0),
        _ => false,
    }
}

/// `data === schema`, for a primitive `enum` member or `const`.
fn strict_eq(a: &K<'_>, b: &K<'_>) -> bool {
    match (a, b) {
        (K::Num(x), K::Num(y)) => x == y,
        (K::Str(x), K::Str(y)) => x == y,
        (K::Bool(x), K::Bool(y)) => x == y,
        (K::Null, K::Null) => true,
        _ => false,
    }
}

/// fast-deep-equal, which ajv compares with: NaN equals itself.
fn deep_eq(a: &K<'_>, b: &K<'_>) -> bool {
    match (a, b) {
        (K::Num(x), K::Num(y)) => x == y || (x.is_nan() && y.is_nan()),
        (K::Undef, K::Undef) | (K::Func, K::Func) => true,
        (K::Arr(x), K::Arr(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|(p, q)| deep_eq(&D::V(p).kind(), &D::V(q).kind()))
        }
        (K::Obj(x), K::Obj(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, p)| {
                    y.get(k)
                        .is_some_and(|q| deep_eq(&D::V(p).kind(), &D::V(q).kind()))
                })
        }
        _ => strict_eq(a, b),
    }
}

/// `getSchemaTypes`.
fn schema_types(o: &Map<String, Value>) -> Result<Vec<String>, String> {
    let mut types: Vec<String> = match kw(o, "type") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|t| t.as_str().map(str::to_owned))
            .collect(),
        Some(Value::String(t)) => vec![t.clone()],
        _ => Vec::new(),
    };
    let nullable = kw(o, "nullable");
    if types.iter().any(|t| t == "null") {
        if nullable == Some(&Value::Bool(false)) {
            return Err("type: null contradicts nullable: false".into());
        }
    } else {
        if types.is_empty() && nullable.is_some() {
            return Err("\"nullable\" cannot be used without \"type\"".into());
        }
        if nullable == Some(&Value::Bool(true)) {
            types.push("null".into());
        }
    }
    Ok(types)
}

fn has_rules(o: &Map<String, Value>) -> bool {
    o.keys().any(|k| RULES.contains(&k.as_str()))
}

/// `alwaysValidSchema`.
fn always_valid(schema: &Value) -> bool {
    match schema {
        Value::Bool(b) => *b,
        Value::Object(o) => !has_rules(o),
        _ => false,
    }
}

/// `new RegExp(pattern, "u")`, as near as the `regex` crate reads it: JS's ASCII `\d` and
/// `\w`, its whitespace `\s`, and `.` stopping at every line terminator.
fn js_regex(pattern: &str) -> Result<regex::Regex, String> {
    const SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
    let mut out = String::new();
    let (mut chars, mut in_class) = (pattern.chars(), false);
    while let Some(c) = chars.next() {
        match (c, in_class) {
            ('\\', _) => match chars.next() {
                Some('d') => out.push_str("[0-9]"),
                Some('D') => out.push_str("[^0-9]"),
                Some('w') => out.push_str("[A-Za-z0-9_]"),
                Some('W') => out.push_str("[^A-Za-z0-9_]"),
                Some('s') => out.push_str(&format!("[{SPACE}]")),
                Some('S') => out.push_str(&format!("[^{SPACE}]")),
                Some(e) => {
                    out.push('\\');
                    out.push(e);
                }
                None => out.push('\\'),
            },
            ('.', false) => out.push_str(r"[^\n\r\x{2028}\x{2029}]"),
            ('[', false) | (']', true) => {
                in_class = c == '[';
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    regex::Regex::new(&out)
        .map_err(|e| format!("SyntaxError: Invalid regular expression: /{pattern}/u: {e}"))
}

/// One ajv instance's documents: the user's schema, or a dialect's meta-schemas.
struct Engine<'a> {
    docs: Vec<(&'a str, &'a Value)>,
    dialect: usize,
    meta: bool,
    /// Nested validations so far: a `$ref` back to its own schema recurses until JS's stack
    /// runs out, and so does this, with the same error.
    depth: std::cell::Cell<u32>,
}

type Out = Result<(), String>;

fn fail(errs: &mut Vec<Issue>, path: &[String], message: String) {
    errs.push(Issue {
        path: path.to_vec(),
        message,
        missing: None,
    });
}

/// `maxLength`/`minLength` and their kin: "must NOT have more (fewer) than N <unit>".
fn count_limits(
    o: &Map<String, Value>,
    names: [&str; 2],
    unit: &str,
    actual: f64,
    path: &[String],
    errs: &mut Vec<Issue>,
) {
    for (name, word) in names.into_iter().zip(["more", "fewer"]) {
        if let Some(lim) = kw(o, name).map(limit)
            && (if word == "more" {
                actual > lim
            } else {
                actual < lim
            })
        {
            fail(
                errs,
                path,
                format!("must NOT have {word} than {} {unit}", number_to_string(lim)),
            );
        }
    }
}

impl<'a> Engine<'a> {
    /// A `$ref`'s target: another meta-schema by URI, or a JSON pointer in the same document.
    fn resolve(&self, doc: usize, reference: &str) -> Result<(usize, &'a Value), String> {
        let missing = || format!("can't resolve reference {reference} from id #");
        let (base, fragment) = reference.split_once('#').unwrap_or((reference, ""));
        let at = if base.is_empty() {
            doc
        } else {
            let current = self.docs[doc].0;
            let dir = &current[..current.rfind('/').map_or(0, |i| i + 1)];
            let full = if base.contains(':') {
                base.to_owned()
            } else {
                format!("{dir}{base}")
            };
            self.docs
                .iter()
                .position(|(id, _)| *id == full)
                .ok_or_else(missing)?
        };
        let mut node = self.docs[at].1;
        if !fragment.is_empty() {
            let rest = fragment.strip_prefix('/').ok_or_else(missing)?;
            for segment in rest.split('/') {
                let segment = percent_decoded(segment)
                    .replace("~1", "/")
                    .replace("~0", "~");
                node = match node {
                    Value::Object(o) => o.get(&segment),
                    Value::Array(a) => segment.parse::<usize>().ok().and_then(|i| a.get(i)),
                    _ => None,
                }
                .ok_or_else(missing)?;
            }
        }
        Ok((at, node))
    }

    /// What ajv refuses while generating code for a schema the meta-schema accepted.
    fn check(&self, schema: &'a Value, seen: &mut Vec<*const Value>) -> Out {
        let Value::Object(o) = schema else {
            return Ok(());
        };
        if !has_rules(o) || seen.contains(&std::ptr::from_ref(schema)) {
            return Ok(());
        }
        seen.push(std::ptr::from_ref(schema));
        if kw(o, "id").is_some() {
            return Err("NOT SUPPORTED: keyword \"id\", use \"$id\" for schema ID".into());
        }
        let next = if self.dialect < 2 {
            &UNSUPPORTED_NEXT[..]
        } else {
            &[]
        };
        let tuple = self.dialect > 0 && matches!(kw(o, "items"), Some(Value::Array(_)));
        let prefix = self.dialect == 0 && kw(o, "prefixItems").is_some();
        if let Some(k) = UNSUPPORTED.iter().chain(next).find(|k| kw(o, k).is_some()) {
            return Err(format!(
                "the Rust port of ajv does not support the keyword \"{k}\""
            ));
        }
        if tuple || prefix {
            return Err("the Rust port of ajv does not support tuple items".into());
        }
        schema_types(o)?;
        if kw(o, "nullable").is_some_and(|n| !n.is_boolean()) {
            return Err("nullable value must be \"boolean\"".into());
        }
        if kw(o, "enum")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            return Err("enum must have non-empty array".into());
        }
        if let Some(Value::String(p)) = kw(o, "pattern") {
            js_regex(p)?;
        }
        if let Some(Value::String(r)) = kw(o, "$ref") {
            self.check(self.resolve(0, r)?.1, seen)?;
        }
        for k in ["not", "propertyNames", "additionalProperties", "items"] {
            if let Some(sub) = kw(o, k) {
                self.check(sub, seen)?;
            }
        }
        for k in ["anyOf", "oneOf", "allOf"] {
            for sub in kw(o, k).and_then(Value::as_array).into_iter().flatten() {
                self.check(sub, seen)?;
            }
        }
        for (name, sub) in kw(o, "properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if name != "__proto__" && !always_valid(sub) {
                self.check(sub, seen)?;
            }
        }
        Ok(())
    }

    /// One schema against one value, every error appended in the order ajv reports it.
    fn validate(
        &self,
        doc: usize,
        schema: &'a Value,
        data: D<'_>,
        path: &mut Vec<String>,
        errs: &mut Vec<Issue>,
    ) -> Out {
        if self.depth.get() > 400 {
            return Err("RangeError: Maximum call stack size exceeded".into());
        }
        self.depth.set(self.depth.get() + 1);
        let out = self.validate_at(doc, schema, data, path, errs);
        self.depth.set(self.depth.get() - 1);
        out
    }

    fn validate_at(
        &self,
        doc: usize,
        schema: &'a Value,
        data: D<'_>,
        path: &mut Vec<String>,
        errs: &mut Vec<Issue>,
    ) -> Out {
        let o = match schema {
            Value::Object(o) => o,
            Value::Bool(false) => {
                fail(errs, path, "boolean schema is false".into());
                return Ok(());
            }
            _ => return Ok(()),
        };
        if !has_rules(o) {
            return Ok(());
        }
        let k = data.kind();
        let types = schema_types(o)?;
        let has_group_rules = |t: &str| {
            GROUPS
                .iter()
                .any(|(g, kws)| *g == t && kws.iter().any(|kwd| kw(o, kwd).is_some()))
        };
        let checked = !types.is_empty() && !(types.len() == 1 && has_group_rules(&types[0]));
        let type_error = || format!("must be {}", Js::opt(kw(o, "type")).to_js_string());
        if checked && !types.iter().any(|t| is_type(t, &k)) {
            fail(errs, path, type_error());
        }
        // Untyped keywords, in rule order.
        if self.meta && (kw(o, "$dynamicRef").is_some() || kw(o, "$recursiveRef").is_some()) {
            self.validate(0, self.docs[0].1, data, path, errs)?;
        }
        if let Some(Value::String(r)) = kw(o, "$ref") {
            let (at, target) = self.resolve(doc, r)?;
            self.validate(at, target, data, path, errs)?;
        }
        if let Some(c) = kw(o, "const") {
            let ck = D::V(c).kind();
            let same = if c.is_object() || c.is_array() {
                deep_eq(&k, &ck)
            } else {
                strict_eq(&k, &ck)
            };
            if !same {
                fail(errs, path, "must be equal to constant".into());
            }
        }
        if let Some(Value::Array(list)) = kw(o, "enum") {
            let hit = list.iter().any(|e| {
                let ek = D::V(e).kind();
                if e.is_object() || e.is_array() {
                    deep_eq(&k, &ek)
                } else {
                    strict_eq(&k, &ek)
                }
            });
            if !hit {
                fail(
                    errs,
                    path,
                    "must be equal to one of the allowed values".into(),
                );
            }
        }
        if let Some(not) = kw(o, "not") {
            let mut scratch = Vec::new();
            if !always_valid(not) {
                self.validate(doc, not, data, path, &mut scratch)?;
            }
            if always_valid(not) || scratch.is_empty() {
                fail(errs, path, "must NOT be valid".into());
            }
        }
        if let Some(Value::Array(list)) = kw(o, "anyOf")
            && !list.iter().any(always_valid)
        {
            let start = errs.len();
            let mut valid = false;
            for sub in list {
                let before = errs.len();
                self.validate(doc, sub, data, path, errs)?;
                if errs.len() == before {
                    valid = true;
                    break;
                }
            }
            if valid {
                errs.truncate(start);
            } else {
                fail(errs, path, "must match a schema in anyOf".into());
            }
        }
        if let Some(Value::Array(list)) = kw(o, "oneOf") {
            let (start, mut valid) = (errs.len(), false);
            for sub in list {
                let before = errs.len();
                if !always_valid(sub) {
                    self.validate(doc, sub, data, path, errs)?;
                }
                // A second passing schema ends it: ajv nests the rest in the branch not taken.
                if errs.len() == before {
                    if valid {
                        valid = false;
                        break;
                    }
                    valid = true;
                }
            }
            if valid {
                errs.truncate(start);
            } else {
                fail(errs, path, "must match exactly one schema in oneOf".into());
            }
        }
        for sub in kw(o, "allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !always_valid(sub) {
                self.validate(doc, sub, data, path, errs)?;
            }
        }
        // The typed groups: each runs on data of its type, and reports the type error itself
        // when it is the schema's one type and nothing checked it up front.
        for (group, keywords) in GROUPS {
            if !keywords.iter().any(|kwd| kw(o, kwd).is_some()) {
                continue;
            }
            if is_type(group, &k) {
                self.group(doc, o, &k, path, errs)?;
            } else if types.len() == 1 && types[0] == group && !checked {
                fail(errs, path, type_error());
            }
        }
        Ok(())
    }

    fn group(
        &self,
        doc: usize,
        o: &'a Map<String, Value>,
        k: &K<'_>,
        path: &mut Vec<String>,
        errs: &mut Vec<Issue>,
    ) -> Out {
        let bound = |name: &str| kw(o, name).map(|v| (limit(v), number_to_string(limit(v))));
        match k {
            K::Num(n) => {
                let n = *n;
                for (name, okstr) in [
                    ("maximum", "<="),
                    ("minimum", ">="),
                    ("exclusiveMaximum", "<"),
                    ("exclusiveMinimum", ">"),
                ] {
                    let Some((lim, shown)) = bound(name) else {
                        continue;
                    };
                    let broken = match name {
                        "maximum" => n > lim,
                        "minimum" => n < lim,
                        "exclusiveMaximum" => n >= lim,
                        _ => n <= lim,
                    };
                    if broken || n.is_nan() {
                        fail(errs, path, format!("must be {okstr} {shown}"));
                    }
                }
                if let Some((m, shown)) = bound("multipleOf") {
                    let res = n / m;
                    if m == 0.0 || !strict_eq(&K::Num(res), &K::Num(parse_int(res))) {
                        fail(errs, path, format!("must be multiple of {shown}"));
                    }
                }
            }
            K::Str(units) => {
                // ajv's `ucs2length`: a surrogate pair is one character.
                let pairs = units.windows(2).filter(|w| {
                    (0xD800..0xDC00).contains(&w[0]) && (0xDC00..0xE000).contains(&w[1])
                });
                let len = (units.len() - pairs.count()) as f64;
                count_limits(o, ["maxLength", "minLength"], "characters", len, path, errs);
                if let Some(Value::String(p)) = kw(o, "pattern")
                    && !js_regex(p)?.is_match(&String::from_utf16_lossy(units))
                {
                    fail(errs, path, format!("must match pattern \"{p}\""));
                }
            }
            K::Arr(items) => self.array(doc, o, items, path, errs)?,
            K::Obj(object) => self.object(doc, o, object, path, errs)?,
            _ => {}
        }
        Ok(())
    }

    fn array(
        &self,
        doc: usize,
        o: &'a Map<String, Value>,
        items: &[Value],
        path: &mut Vec<String>,
        errs: &mut Vec<Issue>,
    ) -> Out {
        count_limits(
            o,
            ["maxItems", "minItems"],
            "items",
            items.len() as f64,
            path,
            errs,
        );
        if let Some(each) = kw(o, "items").filter(|s| !always_valid(s)) {
            for (i, item) in items.iter().enumerate() {
                path.push(i.to_string());
                self.validate(doc, each, D::V(item), path, errs)?;
                path.pop();
            }
        }
        if kw(o, "uniqueItems") == Some(&Value::Bool(true)) && items.len() > 1 {
            let item_types = match kw(o, "items") {
                Some(Value::Object(s)) => schema_types(s)?,
                _ => Vec::new(),
            };
            let optimise =
                !item_types.is_empty() && !item_types.iter().any(|t| t == "object" || t == "array");
            let mut seen: Vec<(String, usize)> = Vec::new();
            'outer: for i in (0..items.len()).rev() {
                let ki = D::V(&items[i]).kind();
                if optimise {
                    if !item_types.iter().any(|t| is_type(t, &ki)) {
                        continue;
                    }
                    let mut key = Js::of(&items[i]).to_js_string();
                    if item_types.len() > 1 && matches!(ki, K::Str(_)) {
                        key.push('_');
                    }
                    if let Some((_, j)) = seen.iter().find(|(s, _)| *s == key) {
                        fail(
                            errs,
                            path,
                            format!(
                                "must NOT have duplicate items (items ## {j} and {i} are identical)"
                            ),
                        );
                        break;
                    }
                    seen.push((key, i));
                } else {
                    for j in (0..i).rev() {
                        if deep_eq(&ki, &D::V(&items[j]).kind()) {
                            fail(
                                errs,
                                path,
                                format!(
                                    "must NOT have duplicate items (items ## {j} and {i} are identical)"
                                ),
                            );
                            break 'outer;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn object(
        &self,
        doc: usize,
        o: &'a Map<String, Value>,
        data: &Map<String, Value>,
        path: &mut Vec<String>,
        errs: &mut Vec<Issue>,
    ) -> Out {
        count_limits(
            o,
            ["maxProperties", "minProperties"],
            "properties",
            data.len() as f64,
            path,
            errs,
        );
        for name in kw(o, "required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if matches!(member(data, name).kind(), K::Undef) {
                errs.push(Issue {
                    path: path.clone(),
                    message: format!("must have required property '{name}'"),
                    missing: Some(name.to_owned()),
                });
            }
        }
        if let Some(names) = kw(o, "propertyNames").filter(|s| !always_valid(s)) {
            for key in data.keys() {
                let before = errs.len();
                self.validate(doc, names, D::V(&Value::String(key.clone())), path, errs)?;
                if errs.len() > before {
                    fail(errs, path, "property name must be valid".into());
                }
            }
        }
        let declared = kw(o, "properties").and_then(Value::as_object);
        if let Some(extra) = kw(o, "additionalProperties").filter(|s| !always_valid(s)) {
            for (key, value) in data {
                if key != "__proto__" && declared.is_some_and(|p| p.contains_key(key)) {
                    continue;
                }
                if *extra == Value::Bool(false) {
                    fail(errs, path, "must NOT have additional properties".into());
                } else if extra.is_object() {
                    path.push(key.clone());
                    self.validate(doc, extra, D::V(value), path, errs)?;
                    path.pop();
                }
            }
        }
        for (name, sub) in declared.into_iter().flatten() {
            let value = member(data, name);
            if name == "__proto__" || always_valid(sub) || matches!(value.kind(), K::Undef) {
                continue;
            }
            path.push(name.clone());
            self.validate(doc, sub, value, path, errs)?;
            path.pop();
        }
        Ok(())
    }
}

/// `parseInt(number)`: the integer prefix of the number's string.
fn parse_int(x: f64) -> f64 {
    let s = number_to_string(x);
    let (sign, body) = s.strip_prefix('-').map_or((1.0, s.as_str()), |b| (-1.0, b));
    let digits: String = body.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

/// A URI fragment's `%XX` escapes decoded.
fn percent_decoded(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story() -> Value {
        json!({
            "type": "object",
            "properties": {
                "acceptance_criteria": { "minItems": 1, "type": "array", "items": { "type": "string", "minLength": 1 }, "title": "at least one", "x-eo-criteria": true },
                "expected": { "type": "string", "minLength": 1, "x-eo-criteria-offer": true },
                "seats": { "type": "integer", "minimum": 0 },
                "tags": { "type": "array", "uniqueItems": true, "items": { "type": "string" } },
            },
            "required": ["acceptance_criteria", "expected"],
        })
    }

    fn messages(shape: Value, spec: Value) -> Vec<(Vec<String>, String)> {
        let issues = issues_of(&Js::of(&shape), &Js::of(&spec)).unwrap();
        issues
            .into_iter()
            .map(|i| (i.path.into_iter().chain(i.missing).collect(), i.message))
            .collect()
    }

    #[test]
    fn labels_and_fields() {
        assert_eq!(
            field_label("steps_to-reproduce".into()).unwrap(),
            "Steps to reproduce"
        );
        assert_eq!(field_label(" __ ".into()).unwrap(), "");
        let fields = spec_fields(story()).unwrap();
        assert_eq!(fields[0]["phrase"], json!("at least one"));
        assert_eq!(fields[0]["kind"], json!("string list"));
        assert_eq!(fields[1]["required"], json!(true));
        assert_eq!(
            criteria_offer_field(story()).unwrap().unwrap()["name"],
            json!("expected")
        );
        assert!(spec_fields(json!({})).is_err());
        assert!(spec_fields(json!({ "properties": { "a": {} }, "required": 3 })).is_err());
    }

    #[test]
    fn issues_follow_ajv() {
        let none: Vec<(Vec<String>, String)> = Vec::new();
        assert_eq!(
            messages(
                story(),
                json!({ "acceptance_criteria": ["x"], "expected": "y" })
            ),
            none
        );
        assert_eq!(
            messages(
                story(),
                json!({ "acceptance_criteria": [""], "seats": 1.5, "tags": ["a", "a"], "touches": 1 })
            ),
            vec![
                (
                    vec!["expected".into()],
                    "must have required property 'expected'".into()
                ),
                (
                    vec!["acceptance_criteria".into(), "0".into()],
                    "must NOT have fewer than 1 characters".into()
                ),
                (vec!["seats".into()], "must be integer".into()),
                (
                    vec!["tags".into()],
                    "must NOT have duplicate items (items ## 1 and 0 are identical)".into()
                ),
            ]
        );
        let shape = json!({ "properties": { "a": { "type": "string", "enum": ["x"] }, "b": { "anyOf": [{ "type": "string" }, { "type": "number" }] } }, "additionalProperties": false, "required": [] });
        assert_eq!(
            messages(shape, json!({ "a": 3, "b": true, "c": 1 })),
            vec![
                (vec![], "must NOT have additional properties".into()),
                (vec!["a".into()], "must be string".into()),
                (
                    vec!["a".into()],
                    "must be equal to one of the allowed values".into()
                ),
                (vec!["b".into()], "must be string".into()),
                (vec!["b".into()], "must be number".into()),
                (vec!["b".into()], "must match a schema in anyOf".into()),
            ]
        );
    }

    #[test]
    fn compiling_refuses_what_ajv_refuses() {
        let err = |shape: Value| {
            issues_of(&Js::of(&shape), &Js::of(&json!({})))
                .err()
                .unwrap_or_default()
        };
        assert_eq!(err(json!("x")), "schema must be object or boolean");
        assert!(err(json!([])).starts_with("schema is invalid: data must be object,boolean, "));
        assert_eq!(
            err(json!({ "properties": { "a": { "minLength": -1, "type": "strin" } } })),
            "schema is invalid: data/properties/a/type must be equal to one of the allowed values, data/properties/a/type must be array, data/properties/a/type must match a schema in anyOf, data/properties/a/minLength must be >= 0"
        );
        assert_eq!(
            err(json!({ "required": ["a", "a"] })),
            "schema is invalid: data/required must NOT have duplicate items (items ## 1 and 0 are identical)"
        );
        assert!(
            err(json!({ "$schema": "http://json-schema.org/draft-04/schema#" }))
                .contains("EO cannot read")
        );
        assert!(err(json!({ "properties": {}, "if": {} })).contains("does not support"));
        assert!(err(json!({ "$schema": "http://json-schema.org/draft-07/schema#", "properties": {}, "items": 1 })).starts_with("schema is invalid: data/items must be object,boolean"));
    }

    #[test]
    fn owned_defaults_and_envelopes() {
        assert_eq!(
            type_owned_spec(story(), Some(json!({ "touches": ["a"], "x": 1 }))).unwrap(),
            json!({ "x": 1 })
        );
        assert!(type_owned_spec(json!({}), None).is_err());
        let shape =
            json!({ "properties": { "a": { "default": [] }, "toString": { "default": 1 } } });
        assert_eq!(
            with_shape_defaults(shape, json!({ "b": 1 })).unwrap(),
            json!({ "b": 1, "a": [] })
        );
        assert_eq!(
            narrow_envelope_field(
                json!({ "type": "string", "minLength": 1 }),
                json!({ "type": "number", "items": {}, "description": "d" })
            )
            .unwrap(),
            json!({ "type": "string", "minLength": 1, "description": "d" })
        );
        assert!(narrow_envelope_field(json!("x"), json!({})).is_err());
        assert_eq!(
            without_eo_keywords(json!({ "type": "string", "x-eo-added": true })).unwrap(),
            json!({ "type": "string" })
        );
    }
}
