//! The Rust port of `AssistOutputSchema` (`packages/core/src/schemas/assist.ts`): what an
//! `assist` run may answer, and the schemas the roles parse on their own — the cards of
//! `assistCard.ts` among them. The unit it is recorded from is `safeParse.ts` beside this crate,
//! whose functions answer what each schema's `safeParse` answers, as data.
//!
//! The schemas are ported as zod 4 (`zod@4.6.7`, English locale) runs them, through a small
//! interpreter of the zod it uses (`Z`): every field checked in the shape's order (the compiled
//! object parser's rules for absent, optional and defaulted keys), unknown keys stripped, a
//! record's keys in JS's own order (array indices first, ascending), an array over its `max`
//! refused before its elements are read, a union answering with its one option that did not
//! abort, a check skipped once an issue aborted (a length check only once one stopped
//! outright), and refinements run on the parsed value. A failure is zod's issue list exactly as
//! `ZodError.issues` holds it: each issue's keys in zod's order, its path, and the locale's
//! sentence or the schema's own. Values are read with JS semantics (`eo_js`); strings are
//! UTF-16 code units, so a lone surrogate survives into the data and into a message.
//!
//! The helpers the refinements call (`trialPlanProblems`, `readActionDefinitionDraft` on a
//! proposed definition) are ported here, building their sentences in code units.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, number_value};
use serde_json::{Map, Value, json};

// ── zod ─────────────────────────────────────────────────────────────────────────────────────

/// `Number.MAX_SAFE_INTEGER`, the bound `.int()` holds an integer to.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0; // recorded-literal: `Number.MAX_SAFE_INTEGER`, which zod reads

// zod's own vocabulary (`zod@4.6.7`: `v4/core/schemas.js`, `checks.js`, `locales/en.js`), which
// the schemas take from the library rather than spell out.
const INVALID_TYPE: &str = "invalid_type"; // recorded-literal: zod's issue code for a value of the wrong type
const INVALID_VALUE: &str = "invalid_value"; // recorded-literal: zod's issue code for a literal or an enum that does not match
const INVALID_UNION: &str = "invalid_union"; // recorded-literal: zod's issue code for a union no option of which holds
const INVALID_KEY: &str = "invalid_key"; // recorded-literal: zod's issue code for a record key its key schema refuses
const INVALID_FORMAT: &str = "invalid_format"; // recorded-literal: zod's issue code for a failed `.regex()`
const TOO_SMALL: &str = "too_small"; // recorded-literal: zod's issue code for a value under its bound
const TOO_BIG: &str = "too_big"; // recorded-literal: zod's issue code for a value over its bound
const SAFEINT: &str = "safeint"; // recorded-literal: the format `.int()` checks (`z.int()`'s `safeint`)
const INT: &str = "int"; // recorded-literal: the origin and the expected type `.int()` names
const REGEX: &str = "regex"; // recorded-literal: the format a `.regex()` issue names
const NONOPTIONAL: &str = "nonoptional"; // recorded-literal: what a required key that is absent is expected to be
const SAFE_INTEGER_NOTE: &str = "Integers must be within the safe integer range."; // recorded-literal: the note `.int()` adds to a value outside the safe integers
const NO_DISCRIMINATOR: &str = "No matching discriminator"; // recorded-literal: the note on a discriminated union none of whose options is named
const INVALID_INPUT: &str = "Invalid input"; // recorded-literal: the English locale's sentence for `invalid_union`
const INVALID_KEY_IN_RECORD: &str = "Invalid key in record"; // recorded-literal: the English locale's sentence for `invalid_key` in a record

/// Whether an issue stops what follows it: zod's `continue`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cont {
    /// No `continue`: aborts the checks after it, but not a length check (`when`).
    Abort,
    /// `continue: true`.
    Go,
    /// `continue: false`: aborts every check after it.
    Stop,
}

/// One issue as zod raises it, finalized in all but its path.
#[derive(Clone, Debug)]
struct Issue {
    /// The keys before `path`, in the order zod writes them (`input`, `inst` and `continue`
    /// are never kept).
    head: Vec<(&'static str, Value)>,
    path: Vec<Value>,
    /// What `finalizeIssue` writes as `message`.
    message: Value,
    /// An issue added as `{ code, message }` keeps `message` before the `path` it is given.
    message_first: bool,
    cont: Cont,
}

impl Issue {
    fn new(head: Vec<(&'static str, Value)>, message: Value, cont: Cont) -> Self {
        Self {
            head,
            path: Vec::new(),
            message,
            message_first: false,
            cont,
        }
    }

    /// `{ code: "custom", path, message }`, as a refinement or `addIssue` raises it.
    fn custom(path: Vec<Value>, message: Value) -> Self {
        let mut issue = Self::new(vec![("code", json!("custom"))], message, Cont::Go);
        issue.path = path;
        issue
    }

    /// `addIssue({ code: "custom", message })`: no path of its own.
    fn custom_here(message: Value) -> Self {
        let mut issue = Self::custom(Vec::new(), message);
        issue.message_first = true;
        issue
    }

    /// `util.prefixIssues`: the key it was found under, in front of its path.
    fn under(mut self, key: Value) -> Self {
        self.path.insert(0, key);
        self
    }

    /// The issue as `ZodError.issues` holds it.
    fn finalized(&self) -> Value {
        let mut out: Map<String, Value> = Map::new();
        for (k, v) in &self.head {
            out.insert((*k).to_owned(), v.clone());
        }
        let path = Value::Array(self.path.clone());
        if self.message_first {
            out.insert("message".into(), self.message.clone());
            out.insert("path".into(), path);
        } else {
            out.insert("path".into(), path);
            out.insert("message".into(), self.message.clone());
        }
        Value::Object(out)
    }
}

/// What one schema's run leaves: the value and the issues, as zod's payload.
struct Payload {
    value: Value,
    issues: Vec<Issue>,
}

impl Payload {
    fn of(value: Value) -> Self {
        Self {
            value,
            issues: Vec::new(),
        }
    }

    /// `util.aborted(payload, from)`.
    fn aborted_from(&self, from: usize) -> bool {
        self.issues[from..].iter().any(|i| i.cont != Cont::Go)
    }

    /// `util.explicitlyAborted(payload)`.
    fn stopped(&self) -> bool {
        self.issues.iter().any(|i| i.cont == Cont::Stop)
    }
}

/// A refinement: reads the parsed value and adds what it finds wrong.
type Refinement = fn(&Value, &mut Vec<Issue>);

/// A string pattern, as `.regex()` tests it, with its source and the schema's sentence.
type Pattern = (fn(&[u16]) -> bool, &'static str, &'static str);

/// One check of a schema, in the order it was chained.
#[derive(Clone)]
enum Check {
    /// `.trim()`.
    Trim,
    /// `.min(n)` on a string or an array, with the schema's own sentence if it has one.
    MinLength(usize, Option<&'static str>),
    /// `.max(n)`.
    MaxLength(usize, Option<&'static str>),
    /// `.regex(pattern, message)`.
    Regex(Pattern),
    /// `.int()`.
    Int,
    /// `.min(v)` (`.nonnegative()`): `>= v`.
    AtLeast(f64),
    /// `.positive()`: `> v`.
    Above(f64),
    /// `.max(v)`: `<= v`.
    AtMost(f64),
    /// `.refine()` or `.superRefine()`.
    Refine(Refinement),
}

/// The zod schemas `AssistOutputSchema` is made of.
#[derive(Clone)]
enum Z {
    Str(Vec<Check>),
    Num(Vec<Check>),
    Bool,
    Null,
    Literal(&'static str),
    Enum(&'static [&'static str]),
    /// An array: its element, its checks, and the sentence its own `error` gives an issue it
    /// raises itself, when it has one.
    Arr(
        Box<Z>,
        Vec<Check>,
        Option<fn(&Js<'_>) -> Option<&'static str>>,
    ),
    Obj(Vec<(&'static str, Z)>, Vec<Check>),
    Record(Box<Z>, Box<Z>),
    Union(Vec<Z>),
    /// `z.discriminatedUnion(key, options)`, every option an object with a literal at `key`.
    Discriminated(&'static str, Vec<Z>),
    Optional(Box<Z>),
    Nullable(Box<Z>),
    Default(Box<Z>, fn() -> Value),
}

/// What a schema says about an absent key: `_zod.optin` and `_zod.optout`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opt {
    None,
    Optional,
    Defaulted,
}

fn string(checks: Vec<Check>) -> Z {
    Z::Str(checks)
}

fn text() -> Z {
    Z::Str(Vec::new())
}

/// `z.string().min(1)`.
fn filled() -> Z {
    Z::Str(vec![Check::MinLength(1, None)])
}

/// `z.string().trim().min(1)`.
fn trimmed() -> Z {
    Z::Str(vec![Check::Trim, Check::MinLength(1, None)])
}

fn number(checks: Vec<Check>) -> Z {
    Z::Num(checks)
}

fn array(element: Z, checks: Vec<Check>) -> Z {
    Z::Arr(Box::new(element), checks, None)
}

fn list(element: Z) -> Z {
    array(element, Vec::new())
}

fn object(shape: Vec<(&'static str, Z)>) -> Z {
    Z::Obj(shape, Vec::new())
}

fn refined(shape: Vec<(&'static str, Z)>, checks: Vec<Refinement>) -> Z {
    Z::Obj(shape, checks.into_iter().map(Check::Refine).collect())
}

fn record(key: Z, value: Z) -> Z {
    Z::Record(Box::new(key), Box::new(value))
}

impl Z {
    fn optional(self) -> Z {
        Z::Optional(Box::new(self))
    }

    fn nullable(self) -> Z {
        Z::Nullable(Box::new(self))
    }

    fn default(self, value: fn() -> Value) -> Z {
        Z::Default(Box::new(self), value)
    }

    fn optin(&self) -> Opt {
        match self {
            Z::Optional(inner) if inner.optin() == Opt::Defaulted => Opt::Defaulted,
            Z::Optional(_) => Opt::Optional,
            Z::Default(..) => Opt::Defaulted,
            Z::Nullable(inner) => inner.optin(),
            Z::Union(options) => {
                let ins: Vec<Opt> = options.iter().map(Z::optin).collect();
                if ins.contains(&Opt::Defaulted) {
                    Opt::Defaulted
                } else if ins.iter().any(|o| *o != Opt::None) {
                    Opt::Optional
                } else {
                    Opt::None
                }
            }
            _ => Opt::None,
        }
    }

    fn optout(&self) -> Opt {
        match self {
            Z::Optional(_) => Opt::Optional,
            Z::Nullable(inner) => inner.optout(),
            Z::Union(options) if options.iter().any(|o| o.optout() == Opt::Optional) => {
                Opt::Optional
            }
            _ => Opt::None,
        }
    }
}

/// The JS `undefined` marker.
fn undefined() -> Value {
    json!({ "$undefined": true })
}

/// A string's code units, or `None` for anything else.
fn units_of(value: &Value) -> Option<Vec<u16>> {
    match Js::of(value).kind() {
        Kind::String(u) => Some(u),
        _ => None,
    }
}

/// Code units as the JSON value that carries them: a plain string, or a `$utf16` marker.
fn units_value(units: &[u16]) -> Value {
    crate::js::utf16_string(units)
}

/// `String.prototype.trim`, on code units.
fn trim(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// `util.codePointLength`: a surrogate pair counts once.
fn code_points(units: &[u16]) -> usize {
    let mut count = units.len();
    let mut i = 0;
    while i + 1 < units.len() {
        if units[i] & 0xfc00 == 0xd800 && units[i + 1] & 0xfc00 == 0xdc00 {
            count -= 1;
            i += 1;
        }
        i += 1;
    }
    count
}

/// `util.parsedType`, then the locale's `getTypeName`: what an `invalid_type` says it got.
fn received(value: &Js<'_>) -> String {
    match value.kind() {
        Kind::Undefined => "undefined".into(),
        Kind::Null => "null".into(),
        Kind::Bool(_) => "boolean".into(),
        Kind::Number(n) if n.is_nan() => "NaN".into(),
        Kind::Number(n) if n.is_infinite() => number_to_string(n),
        Kind::Number(_) => "number".into(),
        Kind::String(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(_) => "object".into(),
    }
}

fn type_sentence(expected: &str, value: &Js<'_>) -> Value {
    json!(format!(
        "Invalid input: expected {expected}, received {}",
        received(value)
    ))
}

/// `{ expected, code: "invalid_type" }`, as a schema raises it of a value of the wrong type.
fn invalid_type(expected: &'static str, value: &Js<'_>) -> Issue {
    let head = vec![("expected", json!(expected)), ("code", json!(INVALID_TYPE))];
    Issue::new(head, type_sentence(expected, value), Cont::Abort)
}

/// `util.stringifyPrimitive` of a string.
fn quoted_value(value: &str) -> String {
    format!("\"{value}\"")
}

/// `{ code: "invalid_value", values }`, as a literal or an enum raises it.
fn invalid_value(values: &[&str]) -> Issue {
    let message = match values {
        [one] => format!("Invalid input: expected {}", quoted_value(one)),
        _ => {
            let joined: Vec<String> = values.iter().map(|v| quoted_value(v)).collect();
            format!("Invalid option: expected one of {}", joined.join("|"))
        }
    };
    let head = vec![("code", json!(INVALID_VALUE)), ("values", json!(values))];
    Issue::new(head, json!(message), Cont::Abort)
}

/// The locale's sentence for a size: `to have >=1 characters`, or `to be >=1` for an origin
/// with no unit.
fn size_sentence(big: bool, origin: &str, bound: f64, inclusive: bool) -> String {
    let (word, sign) = if big {
        ("Too big", "<")
    } else {
        ("Too small", ">")
    };
    let adj = if inclusive {
        format!("{sign}=")
    } else {
        sign.to_owned()
    };
    let bound = number_to_string(bound);
    let unit = match origin {
        "string" => Some("characters"),
        "array" => Some("items"),
        _ => None,
    };
    match unit {
        Some(unit) => format!("{word}: expected {origin} to have {adj}{bound} {unit}"),
        None => format!("{word}: expected {origin} to be {adj}{bound}"),
    }
}

/// A `too_small` or `too_big` issue from a length check.
fn length_issue(big: bool, origin: &'static str, bound: usize, own: Option<&'static str>) -> Issue {
    let (code, key) = if big {
        (TOO_BIG, "maximum")
    } else {
        (TOO_SMALL, "minimum")
    };
    let head = vec![
        ("origin", json!(origin)),
        ("code", json!(code)),
        (key, json!(bound)),
        ("inclusive", json!(true)),
    ];
    let sentence = size_sentence(big, origin, bound as f64, true);
    Issue::new(head, json!(own.map_or(sentence, str::to_owned)), Cont::Go)
}

/// `value.length`, as a length check reads it, and the origin `getLengthableOrigin` names.
fn length_of<'v>(value: &'v Js<'_>) -> (Js<'v>, &'static str) {
    match value.kind() {
        Kind::Array(a) => (Js::owned(json!(a.len() as f64)), "array"),
        Kind::String(u) => (Js::owned(json!(u.len())), "string"),
        Kind::Object(o) => (Js::opt(o.get("length")), "unknown"),
        _ => (Js::UNDEFINED, "unknown"),
    }
}

/// A length check's `when`: a value that is not nullish and has a `length`.
fn has_length(value: &Js<'_>) -> bool {
    !value.is_nullish() && !length_of(value).0.is_undefined()
}

/// Runs a length check: `MinLength` or `MaxLength` on the payload's value.
fn check_length(payload: &mut Payload, big: bool, bound: usize, own: Option<&'static str>) {
    let value = Js::of(&payload.value);
    let (length, origin) = length_of(&value);
    let limit = bound as f64;
    // A string is measured in code points when that can change the answer.
    let units = length.to_number();
    let measured = match value.kind() {
        Kind::String(u) if !big && units >= limit && units < limit * 2.0 => code_points(&u) as f64,
        Kind::String(u) if big && units > limit => code_points(&u) as f64,
        _ => units,
    };
    let fine = if big {
        measured <= limit
    } else {
        measured >= limit
    };
    if !fine {
        payload.issues.push(length_issue(big, origin, bound, own));
    }
}

/// `{ origin: "number", code, minimum|maximum, inclusive }`, from a number's bound.
fn bound_issue(big: bool, bound: f64, inclusive: bool) -> Issue {
    let (code, key) = if big {
        (TOO_BIG, "maximum")
    } else {
        (TOO_SMALL, "minimum")
    };
    let head = vec![
        ("origin", json!("number")),
        ("code", json!(code)),
        (key, number_value(bound)),
        ("inclusive", json!(inclusive)),
    ];
    let sentence = size_sentence(big, "number", bound, inclusive);
    Issue::new(head, json!(sentence), Cont::Go)
}

/// `.int()` on a finite number.
fn check_int(payload: &mut Payload) {
    let n = Js::of(&payload.value).to_number();
    if n.fract() != 0.0 {
        let head = vec![
            ("expected", json!(INT)),
            ("format", json!(SAFEINT)),
            ("code", json!(INVALID_TYPE)),
        ];
        let message = type_sentence(INT, &Js::of(&payload.value));
        payload.issues.push(Issue::new(head, message, Cont::Stop));
        return;
    }
    if n.abs() > MAX_SAFE_INTEGER {
        let big = n > 0.0;
        let (code, key) = if big {
            (TOO_BIG, "maximum")
        } else {
            (TOO_SMALL, "minimum")
        };
        let bound = MAX_SAFE_INTEGER.copysign(n);
        let head = vec![
            ("code", json!(code)),
            (key, number_value(bound)),
            ("note", json!(SAFE_INTEGER_NOTE)),
            ("origin", json!(INT)),
            ("inclusive", json!(true)),
        ];
        let sentence = size_sentence(big, INT, bound, true);
        payload
            .issues
            .push(Issue::new(head, json!(sentence), Cont::Go));
    }
}

/// zod's `runChecks`: each check in turn, skipped once an issue aborted — a length check only
/// once one stopped outright, and only on a value with a `length`.
fn run_checks(payload: &mut Payload, checks: &[Check]) {
    if checks.is_empty() {
        return;
    }
    let mut aborted = payload.aborted_from(0);
    for check in checks {
        if let Check::MinLength(..) | Check::MaxLength(..) = check {
            if payload.stopped() || !has_length(&Js::of(&payload.value)) {
                continue;
            }
        } else if aborted {
            continue;
        }
        let before = payload.issues.len();
        match check {
            Check::Trim => {
                let units = units_of(&payload.value).unwrap_or_default();
                payload.value = units_value(trim(&units));
            }
            Check::MinLength(n, own) => check_length(payload, false, *n, *own),
            Check::MaxLength(n, own) => check_length(payload, true, *n, *own),
            Check::Regex((test, source, message)) => {
                if !test(&units_of(&payload.value).unwrap_or_default()) {
                    let head = vec![
                        ("origin", json!("string")),
                        ("code", json!(INVALID_FORMAT)),
                        ("format", json!(REGEX)),
                        ("pattern", json!(source)),
                    ];
                    payload
                        .issues
                        .push(Issue::new(head, json!(message), Cont::Go));
                }
            }
            Check::Int => check_int(payload),
            Check::AtLeast(v) | Check::Above(v) | Check::AtMost(v) => {
                let n = Js::of(&payload.value).to_number();
                let (big, inclusive) = match check {
                    Check::AtLeast(_) => (false, true),
                    Check::Above(_) => (false, false),
                    _ => (true, true),
                };
                let fine = match (big, inclusive) {
                    (true, _) => n <= *v,
                    (false, true) => n >= *v,
                    (false, false) => n > *v,
                };
                if !fine {
                    payload.issues.push(bound_issue(big, *v, inclusive));
                }
            }
            Check::Refine(refine) => refine(&payload.value, &mut payload.issues),
        }
        if payload.issues.len() > before && !aborted {
            aborted = payload.aborted_from(before);
        }
    }
}

/// `schema._zod.run({ value, issues: [] })`.
fn run(schema: &Z, value: Value) -> Payload {
    let mut payload = Payload::of(value);
    let checks: &[Check] = match schema {
        Z::Str(checks) | Z::Num(checks) | Z::Arr(_, checks, _) | Z::Obj(_, checks) => checks,
        _ => &[],
    };
    let parsed = parse(schema, &mut payload);
    if parsed {
        run_checks(&mut payload, checks);
    }
    payload
}

/// A schema's own parse. False where it answered without its checks running at all (a union,
/// whose options ran their own; an array refused at its cap).
fn parse(schema: &Z, payload: &mut Payload) -> bool {
    let input = Js::of(&payload.value);
    match schema {
        Z::Str(_) => {
            if !matches!(input.kind(), Kind::String(_)) {
                let issue = invalid_type("string", &input);
                payload.issues.push(issue);
            }
        }
        Z::Num(_) => match input.kind() {
            Kind::Number(n) if n.is_finite() => payload.value = number_value(n),
            Kind::Number(n) => {
                let mut issue = invalid_type("number", &input);
                let said = if n.is_nan() {
                    "NaN".to_owned()
                } else {
                    number_to_string(n)
                };
                issue.head.push(("received", json!(said)));
                payload.issues.push(issue);
            }
            _ => {
                let issue = invalid_type("number", &input);
                payload.issues.push(issue);
            }
        },
        Z::Bool => {
            if !matches!(input.kind(), Kind::Bool(_)) {
                let issue = invalid_type("boolean", &input);
                payload.issues.push(issue);
            }
        }
        Z::Null => {
            if !input.is_null() {
                let issue = invalid_type("null", &input);
                payload.issues.push(issue);
            }
        }
        Z::Literal(literal) => {
            if !input.is_str(literal) {
                payload.issues.push(invalid_value(&[*literal]));
            }
        }
        Z::Enum(values) => {
            if !values.iter().any(|v| input.is_str(v)) {
                payload.issues.push(invalid_value(values));
            }
        }
        Z::Arr(element, checks, error) => return parse_array(payload, element, checks, *error),
        Z::Obj(shape, _) => parse_object(payload, shape),
        Z::Record(key, value) => parse_record(payload, key, value),
        Z::Union(options) => {
            *payload = parse_union(options, std::mem::take(&mut payload.value));
            return false;
        }
        Z::Discriminated(key, options) => {
            let Kind::Object(o) = input.kind() else {
                let head = vec![("code", json!(INVALID_TYPE)), ("expected", json!("object"))];
                let issue = Issue::new(head, type_sentence("object", &input), Cont::Abort);
                payload.issues.push(issue);
                return false;
            };
            let tag = Js::opt(o.get(*key));
            let chosen = options.iter().find(|option| match option {
                Z::Obj(shape, _) => shape
                    .iter()
                    .any(|(k, z)| k == key && matches!(z, Z::Literal(l) if tag.is_str(l))),
                _ => false,
            });
            if let Some(option) = chosen {
                *payload = run(option, std::mem::take(&mut payload.value));
                return false;
            }
            let tags: Vec<Value> = options.iter().filter_map(|o| literal_at(o, key)).collect();
            let listed: Vec<String> = tags
                .iter()
                .map(|t| format!("'{}'", t.as_str().unwrap_or_default()))
                .collect();
            let head = vec![
                ("code", json!(INVALID_UNION)),
                ("errors", json!([])),
                ("note", json!(NO_DISCRIMINATOR)),
                ("discriminator", json!(key)),
                ("options", Value::Array(tags)),
            ];
            let message = format!(
                "Invalid discriminator value. Expected {}",
                listed.join(" | ")
            );
            let mut issue = Issue::new(head, json!(message), Cont::Abort);
            issue.path = vec![json!(key)];
            payload.issues.push(issue);
            return false;
        }
        Z::Optional(inner) => {
            if !input.is_undefined() {
                *payload = run(inner, std::mem::take(&mut payload.value));
            } else if inner.optin() == Opt::Defaulted {
                // Only a defaulted inner substitutes for absence; a failure there is dropped.
                let result = run(inner, undefined());
                payload.value = if result.issues.is_empty() {
                    result.value
                } else {
                    undefined()
                };
            }
            return false;
        }
        Z::Nullable(inner) => {
            if !input.is_null() {
                *payload = run(inner, std::mem::take(&mut payload.value));
            }
            return false;
        }
        Z::Default(inner, fallback) => {
            if input.is_undefined() {
                payload.value = fallback();
            } else {
                *payload = run(inner, std::mem::take(&mut payload.value));
                if Js::of(&payload.value).is_undefined() {
                    payload.value = fallback();
                }
            }
            return false;
        }
    }
    true
}

/// The literal an option of a discriminated union holds at `key`.
fn literal_at(option: &Z, key: &str) -> Option<Value> {
    let Z::Obj(shape, _) = option else {
        return None;
    };
    shape.iter().find_map(|(k, z)| match z {
        Z::Literal(l) if *k == key => Some(json!(l)),
        _ => None,
    })
}

/// `$ZodArray`'s parse, after `capSize`: an array longer than a leading `max` answers with that
/// one issue, its elements unread.
fn parse_array(
    payload: &mut Payload,
    element: &Z,
    checks: &[Check],
    error: Option<fn(&Js<'_>) -> Option<&'static str>>,
) -> bool {
    let input = Js::of(&payload.value);
    let Kind::Array(items) = input.kind() else {
        let mut issue = invalid_type("array", &input);
        if let Some(own) = error.and_then(|e| e(&input)) {
            issue.message = json!(own);
        }
        payload.issues.push(issue);
        return true;
    };
    for check in checks {
        match check {
            Check::MinLength(..) => {}
            Check::MaxLength(max, own) if items.len() > *max => {
                let mut issue = length_issue(true, "array", *max, *own);
                issue.cont = Cont::Stop;
                payload.issues.push(issue);
                return true;
            }
            Check::MaxLength(..) => {}
            _ => break,
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut issues = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let result = run(element, item.clone());
        issues.extend(result.issues.into_iter().map(|issue| issue.under(json!(i))));
        out.push(result.value);
    }
    payload.issues.extend(issues);
    payload.value = Value::Array(out);
    true
}

/// `$ZodObjectJIT`'s compiled parser: the shape's keys in order, each by what it says of an
/// absent key; anything else in the input is left behind.
fn parse_object(payload: &mut Payload, shape: &[(&'static str, Z)]) {
    let input = Js::of(&payload.value);
    let Kind::Object(fields) = input.kind() else {
        let issue = invalid_type("object", &input);
        payload.issues.push(issue);
        return;
    };
    let mut out = Map::new();
    let mut issues = Vec::new();
    for (key, schema) in shape {
        let present = fields.contains_key(*key);
        let result = run(schema, fields.get(*key).cloned().unwrap_or_else(undefined));
        let (optin, optout) = (schema.optin(), schema.optout());
        let defined = !Js::of(&result.value).is_undefined();
        if optin != Opt::None && optout == Opt::Optional {
            if result.issues.is_empty() || present {
                issues.extend(under(result.issues, key));
                let keep = if optin == Opt::Optional {
                    present
                } else {
                    defined || present
                };
                if keep {
                    out.insert((*key).to_owned(), result.value);
                }
            }
        } else if optin == Opt::None {
            let none = result.issues.is_empty();
            issues.extend(under(result.issues, key));
            if !present && none {
                let head = vec![
                    ("code", json!(INVALID_TYPE)),
                    ("expected", json!(NONOPTIONAL)),
                ];
                let message = type_sentence(NONOPTIONAL, &Js::UNDEFINED);
                let mut issue = Issue::new(head, message, Cont::Abort);
                issue.path = vec![json!(key)];
                issues.push(issue);
            }
            if present {
                out.insert((*key).to_owned(), result.value);
            }
        } else {
            issues.extend(under(result.issues, key));
            if optin == Opt::Defaulted || defined || present {
                out.insert((*key).to_owned(), result.value);
            }
        }
    }
    payload.issues.extend(issues);
    payload.value = Value::Object(out);
}

/// `util.prefixIssues(key, issues)`.
fn under(issues: Vec<Issue>, key: &str) -> impl Iterator<Item = Issue> {
    let key = json!(key);
    issues
        .into_iter()
        .map(move |issue| issue.under(key.clone()))
}

/// An array index as JS orders it: before every other key, ascending.
/// (From `rust/core-schemas-clarification-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// An object's own keys in the order JS gives them (`Reflect.ownKeys`).
fn js_keys(fields: &Map<String, Value>) -> Vec<&String> {
    let mut keys: Vec<&String> = fields.keys().collect();
    keys.sort_by_key(|k| array_index(k).map_or((1, 0), |n| (0, n)));
    keys
}

/// `$ZodRecord`'s parse, for a key schema that names no keys of its own.
fn parse_record(payload: &mut Payload, key_schema: &Z, value_schema: &Z) {
    let input = Js::of(&payload.value);
    let Kind::Object(fields) = input.kind() else {
        let issue = invalid_type("record", &input);
        payload.issues.push(issue);
        return;
    };
    let mut out = Map::new();
    let mut issues = Vec::new();
    for key in js_keys(fields) {
        if key == "__proto__" {
            continue;
        }
        let checked = run(key_schema, json!(key));
        if !checked.issues.is_empty() {
            let found: Vec<Value> = checked.issues.iter().map(Issue::finalized).collect();
            let head = vec![
                ("code", json!(INVALID_KEY)),
                ("origin", json!("record")),
                ("issues", Value::Array(found)),
            ];
            let mut issue = Issue::new(head, json!(INVALID_KEY_IN_RECORD), Cont::Abort);
            issue.path = vec![json!(key)];
            issues.push(issue);
            continue;
        }
        let result = run(
            value_schema,
            fields.get(key.as_str()).cloned().unwrap_or_default(),
        );
        issues.extend(under(result.issues, key));
        out.insert(key.clone(), result.value);
    }
    payload.issues.extend(issues);
    payload.value = Value::Object(out);
}

/// `$ZodUnion`'s parse: the first option that holds; else the one option whose issues did not
/// abort; else `invalid_union`, with every option's issues.
fn parse_union(options: &[Z], value: Value) -> Payload {
    let mut results = Vec::new();
    for option in options {
        let result = run(option, value.clone());
        if result.issues.is_empty() {
            return result;
        }
        results.push(result);
    }
    let mut going = results.iter().filter(|r| !r.aborted_from(0));
    if let (Some(_), None) = (going.next(), going.next()) {
        let index = results
            .iter()
            .position(|r| !r.aborted_from(0))
            .unwrap_or_default();
        return results.swap_remove(index);
    }
    let errors: Vec<Value> = results
        .iter()
        .map(|r| Value::Array(r.issues.iter().map(Issue::finalized).collect()))
        .collect();
    let head = vec![
        ("code", json!(INVALID_UNION)),
        ("errors", Value::Array(errors)),
    ];
    let mut payload = Payload::of(value);
    payload
        .issues
        .push(Issue::new(head, json!(INVALID_INPUT), Cont::Abort));
    payload
}

/// `schema.safeParse(value)`, as data: `{ success: true, data }` or `{ success: false, issues }`.
fn safe_parse(schema: &Z, value: Value) -> Value {
    let result = run(schema, value);
    if result.issues.is_empty() {
        return json!({ "success": true, "data": result.value });
    }
    let issues: Vec<Value> = result.issues.iter().map(Issue::finalized).collect();
    json!({ "success": false, "issues": issues })
}

// ── Reading a parsed value ──────────────────────────────────────────────────────────────────

/// `value[key]`, missing (or `undefined`) as `None`.
fn field<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    value.get(key).filter(|v| !Js::of(v).is_undefined())
}

/// `(value[key] ?? []).length`.
fn count(value: &Value, key: &str) -> usize {
    field(value, key)
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

fn is_null(value: &Value, key: &str) -> bool {
    field(value, key).is_some_and(Value::is_null)
}

fn absent(value: &Value, key: &str) -> bool {
    field(value, key).is_none()
}

fn items<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    field(value, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A string field's code units (empty where it is not one).
fn units(value: &Value, key: &str) -> Vec<u16> {
    field(value, key).and_then(units_of).unwrap_or_default()
}

/// A sentence built as a template literal builds it: text, and the strings it interpolates,
/// in code units.
#[derive(Default)]
struct Sentence(Vec<u16>);

impl Sentence {
    fn new(text: &str) -> Self {
        Self(text.encode_utf16().collect())
    }

    fn s(mut self, text: &str) -> Self {
        self.0.extend(text.encode_utf16());
        self
    }

    fn u(mut self, units: &[u16]) -> Self {
        self.0.extend_from_slice(units);
        self
    }

    /// `"${units}"`.
    fn q(self, units: &[u16]) -> Self {
        self.s("\"").u(units).s("\"")
    }

    fn value(self) -> Value {
        units_value(&self.0)
    }
}

/// `new Set(...)` of strings, in insertion order.
#[derive(Default)]
struct Seen(Vec<Vec<u16>>);

impl Seen {
    fn has(&self, units: &[u16]) -> bool {
        self.0.iter().any(|u| u == units)
    }

    fn add(&mut self, units: Vec<u16>) {
        if !self.has(&units) {
            self.0.push(units);
        }
    }
}

// ── packages/core/src/schemas/modules.ts ────────────────────────────────────────────────────

// recorded-literal: the constant MODULE_ENV_NAME_MESSAGE from @eo/core
const MODULE_ENV_NAME_MESSAGE: &str =
    "Use an environment-variable name: letters, digits and underscores, not starting with a digit.";
const MODULE_DESCRIPTION: &str = "A module needs a description — it is how anyone finds it again.";
const TEST_DESCRIPTION: &str =
    "A test case needs a description — it is what the module page lists it by.";
const TEST_SOURCE: &str = "A test case needs source: an ES module whose default export is an async function taking the harness.";
const SLUG_MESSAGE: &str = "Use lowercase letters, digits, hyphens and underscores.";

fn ascii(unit: u16, test: fn(&u8) -> bool) -> bool {
    u8::try_from(unit).is_ok_and(|b| test(&b))
}

/// `MODULE_ENV_NAME_PATTERN`: `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn env_name(units: &[u16]) -> bool {
    let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let first = |b: &u8| b.is_ascii_alphabetic() || *b == b'_';
    matches!(units, [head, rest @ ..] if ascii(*head, first) && rest.iter().all(|u| ascii(*u, word)))
}

/// `/^[a-z0-9_-]+$/`.
fn slug(units: &[u16]) -> bool {
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-';
    !units.is_empty() && units.iter().all(|u| ascii(*u, allowed))
}

/// `StepInputValueSchema`: `z.union([z.string(), z.number(), z.boolean()])`.
fn step_input_value() -> Z {
    Z::Union(vec![text(), number(vec![]), Z::Bool])
}

/// `StepInputsSchema`.
fn step_inputs() -> Z {
    record(text(), step_input_value())
}

/// `ModuleInputSchema`.
fn module_input() -> Z {
    object(vec![
        ("type", Z::Enum(&["string", "number", "boolean"])),
        ("description", text().optional()),
        (
            "default",
            Z::Union(vec![text(), number(vec![]), Z::Bool, Z::Null]).optional(),
        ),
    ])
}

/// `ModuleNeedsSchema`.
fn module_needs() -> Z {
    let env = (
        env_name as fn(&[u16]) -> bool,
        "/^[A-Za-z_][A-Za-z0-9_]*$/", // recorded-literal: `MODULE_ENV_NAME_PATTERN.toString()`, a regex literal in @eo/core
        MODULE_ENV_NAME_MESSAGE,
    );
    let no = || Z::Bool.default(|| json!(false));
    object(vec![
        ("bin", list(filled()).default(|| json!([]))),
        (
            "env",
            list(string(vec![Check::Regex(env)])).default(|| json!([])),
        ),
        ("network", no()),
        ("item", no()),
        ("comment", no()),
        ("attach", no()),
        ("create", no()),
    ])
}

/// `ModuleManifestSchema`.
fn module_manifest() -> Z {
    let needs = || json!({ "bin": [], "env": [], "network": false, "item": false, "comment": false, "attach": false, "create": false });
    object(vec![
        ("name", filled()),
        (
            "description",
            string(vec![Check::MinLength(1, Some(MODULE_DESCRIPTION))]),
        ),
        (
            "inputs",
            record(text(), module_input()).default(|| json!({})),
        ),
        ("needs", module_needs().default(needs)),
        ("results", array(filled(), vec![Check::MinLength(1, None)])),
        ("sideEffects", Z::Bool.optional()),
        ("watch", Z::Bool.optional()),
        ("entryCheck", Z::Bool.optional()),
    ])
}

/// `ModuleTestCaseInputSchema`.
fn module_test_case() -> Z {
    object(vec![
        (
            "description",
            string(vec![
                Check::Trim,
                Check::MinLength(1, Some(TEST_DESCRIPTION)),
            ]),
        ),
        (
            "source",
            string(vec![Check::MinLength(1, Some(TEST_SOURCE))]),
        ),
    ])
}

// ── packages/core/src/schemas/configure.ts ──────────────────────────────────────────────────

// recorded-literal: the constant PROPOSED_MODULE_NEEDS_TESTS from @eo/core
const PROPOSED_MODULE_NEEDS_TESTS: &str = concat!(
    "A proposed module must come with its test cases: at least one entry in `tests`, each { description, source }, where source is ",
    "an ES module whose default export is an async function taking the harness and driving the module with harness.run. ",
    "A module with no tests cannot be approved, so a pipeline naming it could never be published — write the cases and propose it again.",
);

/// `{ error: (issue) => (issue.input === undefined ? PROPOSED_MODULE_NEEDS_TESTS : undefined) }`.
fn needs_tests(input: &Js<'_>) -> Option<&'static str> {
    input.is_undefined().then_some(PROPOSED_MODULE_NEEDS_TESTS)
}

/// `ProposedModuleSchema`.
fn proposed_module() -> Z {
    let slug = (slug as fn(&[u16]) -> bool, "/^[a-z0-9_-]+$/", SLUG_MESSAGE); // recorded-literal: the slug's regex literal in @eo/core, as `toString()` writes it
    let tests = vec![Check::MinLength(1, Some(PROPOSED_MODULE_NEEDS_TESTS))];
    object(vec![
        ("name", filled()),
        ("slug", string(vec![Check::Regex(slug)])),
        ("description", filled()),
        ("code", filled()),
        ("manifest", module_manifest()),
        ("originalScript", text().nullable().default(|| Value::Null)),
        ("why", filled()),
        (
            "tests",
            Z::Arr(Box::new(module_test_case()), tests, Some(needs_tests)),
        ),
    ])
}

/// `StepBriefPartSchema`, and `StepBriefSchema` is a list of them.
fn step_brief() -> Z {
    list(Z::Discriminated(
        "show",
        vec![
            object(vec![("show", Z::Literal("output")), ("step", filled())]),
            object(vec![
                ("show", Z::Literal("comment")),
                ("kind", filled().optional()),
                ("role", filled().optional()),
            ]),
            object(vec![("show", Z::Literal("field")), ("field", filled())]),
        ],
    ))
}

/// `z.number().int().positive()`.
fn positive_int() -> Z {
    number(vec![Check::Int, Check::Above(0.0)])
}

/// `z.number().int().min(0)`.
fn whole() -> Z {
    number(vec![Check::Int, Check::AtLeast(0.0)])
}

/// `DraftStepSchema`.
fn draft_step_shape() -> Vec<(&'static str, Z)> {
    vec![
        ("id", text()),
        ("position", number(vec![])),
        ("name", text()),
        ("type", Z::Enum(&["agent", "user", "builtin", "module"])),
        ("entryAction", text().nullable()),
        ("instructionsSummary", text().nullable()),
        ("isTerminal", Z::Bool),
        ("planMode", Z::Bool),
        ("agent", text().nullable()),
        ("brief", step_brief().optional()),
    ]
}

/// `DraftRouteSchema`.
fn draft_route_shape() -> Vec<(&'static str, Z)> {
    vec![
        ("fromStepId", text()),
        ("resultKey", text()),
        ("label", text()),
        ("tone", Z::Enum(&["success", "warning", "info", "danger"])),
        ("target", text()),
        ("position", number(vec![])),
    ]
}

/// `EntryRuleSchema`.
fn entry_rule() -> Z {
    object(vec![
        ("kind", filled()),
        ("field", filled().optional()),
        ("module", filled().optional()),
        ("moduleVersion", positive_int().optional()),
        ("timeoutMs", positive_int().optional()),
        (
            "types",
            array(filled(), vec![Check::MinLength(1, None)]).optional(),
        ),
        ("message", filled().optional()),
    ])
}

/// `PipelineDraftSchema`, with `AssistDraftSchema`'s fields put in its place.
fn pipeline_draft_shape(
    steps: Z,
    routes: Z,
    extra: Vec<(&'static str, Z)>,
) -> Vec<(&'static str, Z)> {
    let mut shape = vec![
        ("name", filled().optional()),
        ("steps", steps),
        ("routes", routes),
        ("entryStepId", text()),
        ("entryRules", list(entry_rule()).optional()),
        ("removes", list(text()).default(|| json!([]))),
        ("rationale", filled()),
    ];
    shape.extend(extra);
    shape
}

// ── packages/core/src/schemas/actionDefinition.ts ───────────────────────────────────────────

// recorded-literal: the constant UNDISPATCHED_ACTIONS from @eo/core
const UNDISPATCHED_ACTIONS: [&str; 5] = ["respond", "interpret", "assist", "scenario", "clarify"];
// recorded-literal: the constant RESERVED_ANSWER_FIELDS from @eo/core
const RESERVED_ANSWER_FIELDS: [&str; 2] = ["result", "summary"];

/// `ACTION_KEY_PATTERN`: `/^[a-z0-9_]+$/`.
fn action_key(units: &[u16]) -> bool {
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_';
    !units.is_empty() && units.iter().all(|u| ascii(*u, allowed))
}

/// `ProposedActionShape`.
fn proposed_action_shape() -> Vec<(&'static str, Z)> {
    let empty = || json!("");
    let field = object(vec![
        ("name", text()),
        (
            "type",
            Z::Enum(&["string", "number", "integer", "boolean", "string_list"]),
        ),
        ("required", Z::Bool.default(|| json!(false))),
        ("description", text().default(empty)),
    ]);
    let result = object(vec![
        ("key", text()),
        ("label", text().default(empty)),
        ("meaning", text().default(empty)),
    ]);
    vec![
        ("role", text()),
        ("action", text()),
        ("description", text().default(empty)),
        ("results", list(result)),
        ("fields", list(field).default(|| json!([]))),
    ]
}

/// `ProposedActionSchema`'s refinement: each field named, once; then whatever
/// `readActionDefinitionDraft` refuses of `proposedActionDraft(proposed)`.
fn proposed_action_problems(proposed: &Value, issues: &mut Vec<Issue>) {
    let fields = items(proposed, "fields");
    let mut names = Seen::default();
    for field in fields {
        let name = units(field, "name");
        if trim(&name).is_empty() {
            let message =
                Sentence::new("A field needs a name: it is the property the answer carries.");
            issues.push(Issue::custom(vec![json!("fields")], message.value()));
        } else if names.has(&name) {
            let message = Sentence::new("The field ")
                .q(&name)
                .s(" is listed more than once; each field is one property of the answer.");
            issues.push(Issue::custom(vec![json!("fields")], message.value()));
        }
        names.add(name);
    }
    for problem in action_draft_problems(proposed) {
        issues.push(Issue::custom_here(problem));
    }
}

/// `readActionDefinitionDraft(proposedActionDraft(proposed))`'s problems. The draft always
/// parses: it is built from what the shape already parsed.
fn action_draft_problems(proposed: &Value) -> Vec<Value> {
    let mut problems = Vec::new();
    let role = units(proposed, "role");
    let role = trim(&role);
    if role.is_empty() {
        problems.push(Sentence::new("A definition needs the role it is defined for.").value());
    }
    let action = units(proposed, "action");
    if !action_key(&action) {
        let message = Sentence::new("The action ")
            .q(&action)
            .s(" must be lowercase letters, digits and underscores only.");
        problems.push(message.value());
    }
    if UNDISPATCHED_ACTIONS
        .iter()
        .any(|a| a.encode_utf16().eq(action.iter().copied()))
    {
        let message = Sentence::new("The action ").q(&action).s(
            " cannot be defined: no pipeline step dispatches it, and EO reads its answer itself.",
        );
        problems.push(message.value());
    }
    let results = items(proposed, "results");
    if results.is_empty() {
        let message =
            "An action needs at least one result: a run has to be able to say how it ended.";
        problems.push(Sentence::new(message).value());
    }
    let (mut seen, mut duplicated) = (Seen::default(), Seen::default());
    for result in results {
        let key = units(result, "key");
        if !action_key(&key) {
            let message = Sentence::new("The result key ")
                .q(&key)
                .s(" must be lowercase letters, digits and underscores only.");
            problems.push(message.value());
        }
        if seen.has(&key) {
            duplicated.add(key.clone());
        }
        seen.add(key);
    }
    for key in &duplicated.0 {
        let message = Sentence::new("The result key ")
            .q(key)
            .s(" is declared more than once; each key names one outcome.");
        problems.push(message.value());
    }
    problems.extend(field_problems(items(proposed, "fields")));
    problems
}

/// `fieldProblems(fieldsFromList(fields))`: what is wrong with the JSON Schema the list makes.
/// That document is `{}`, or `{ type: "object", properties, required? }`, so what can be
/// wrong is a reserved name, and a name required twice — which ajv refuses as a schema whose
/// `required` repeats an item.
fn field_problems(fields: &[Value]) -> Vec<Value> {
    let mut problems = Vec::new();
    if fields.is_empty() {
        return problems;
    }
    let proto: Vec<u16> = "__proto__".encode_utf16().collect();
    let mut named = Seen::default();
    for field in fields {
        let name = units(field, "name");
        // An object assigned to `__proto__` becomes the prototype, not a property.
        if name != proto {
            named.add(name);
        }
    }
    let required: Vec<Vec<u16>> = fields
        .iter()
        .filter(|f| field(f, "required").and_then(Value::as_bool) == Some(true))
        .map(|f| units(f, "name"))
        .collect();
    for name in &required {
        named.add(name.clone());
    }
    for reserved in RESERVED_ANSWER_FIELDS {
        if named.has(&reserved.encode_utf16().collect::<Vec<_>>()) {
            let message = Sentence::new("A field may not be named ")
                .q(&reserved.encode_utf16().collect::<Vec<_>>())
                .s(": every answer already has one, and EO writes it.");
            problems.push(message.value());
        }
    }
    // ajv's `uniqueItems`, as it walks `required` from the end: the first item, from there,
    // that appears again after it.
    let repeat = (0..required.len()).rev().find_map(|i| {
        (i + 1..required.len())
            .find(|j| required[*j] == required[i])
            .map(|j| (i, j))
    });
    if let Some((i, j)) = repeat {
        let message = format!(
            "The fields are not a JSON Schema EO can read: schema is invalid: data/required must NOT have duplicate items (items ## {j} and {i} are identical)"
        );
        problems.push(json!(message));
    }
    problems
}

/// `ProposedActionsSchema`'s refinement: each role's action proposed once.
fn proposed_actions_once(actions: &Value, issues: &mut Vec<Issue>) {
    let mut seen = Seen::default();
    for (index, entry) in actions
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
    {
        let role = units(entry, "role");
        let role = trim(&role);
        let action = units(entry, "action");
        let pair: Vec<u16> = Sentence::new("").u(role).s(" ").u(&action).0;
        if seen.has(&pair) {
            let message =
                Sentence::new("The ").u(role).s(" role's ").q(&action).s(
                    " action is proposed more than once; a draft defines each role's action once.",
                );
            issues.push(Issue::custom(vec![json!(index)], message.value()));
        }
        seen.add(pair);
    }
}

/// `ProposedActionsSchema`.
fn proposed_actions() -> Z {
    let action = refined(proposed_action_shape(), vec![proposed_action_problems]);
    array(action, vec![Check::Refine(proposed_actions_once)])
}

// ── packages/core/src/schemas/refine.ts and discussion.ts ───────────────────────────────────

const TOUCHES_MESSAGE: &str = "must be a repository-relative path, with no spaces";
const ITEM_KEY_MESSAGE: &str = "must be a ticket key, like \"EO-42\"";

/// `/^\S+$/`.
fn no_space(units: &[u16]) -> bool {
    let space = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    !units.is_empty() && !units.iter().any(space)
}

/// `/-\d+$/`.
fn item_key(units: &[u16]) -> bool {
    let digits = units
        .iter()
        .rev()
        .take_while(|u| ascii(**u, u8::is_ascii_digit))
        .count();
    digits > 0 && units.len() > digits && units[units.len() - digits - 1] == u16::from(b'-')
}

/// `z.string().min(1).regex(/^\S+$/, ...)`, a path a story touches.
fn touched_path() -> Z {
    let pattern = (no_space as fn(&[u16]) -> bool, "/^\\S+$/", TOUCHES_MESSAGE); // recorded-literal: the regex literal `/^\S+$/` in @eo/core, as `toString()` writes it
    string(vec![Check::MinLength(1, None), Check::Regex(pattern)])
}

/// `ItemKeySchema`.
fn item_key_schema() -> Z {
    let pattern = (item_key as fn(&[u16]) -> bool, "/-\\d+$/", ITEM_KEY_MESSAGE); // recorded-literal: the regex literal `/-\d+$/` in @eo/core, as `toString()` writes it
    string(vec![
        Check::Trim,
        Check::MinLength(1, None),
        Check::Regex(pattern),
    ])
}

/// `PlannedStorySchema`.
fn planned_story() -> Z {
    let dependency = Z::Union(vec![
        whole(),
        object(vec![
            ("story", whole()),
            ("wait", Z::Enum(&["finished", "reached", "none"])),
            ("step", filled().optional()),
        ]),
    ]);
    object(vec![
        ("title", filled()),
        ("repository", text().optional()),
        ("body", text()),
        (
            "acceptance_criteria",
            array(filled(), vec![Check::MinLength(1, None)]),
        ),
        ("depends_on", list(dependency).default(|| json!([]))),
        ("touches", list(touched_path()).default(|| json!([]))),
        ("base_branch", text().optional()),
        ("existing_branch", text().optional()),
        ("priority", whole().optional()),
    ])
}

/// `DiscussionQuestionSchema`.
fn discussion_question() -> Z {
    let options = array(
        filled(),
        vec![Check::MinLength(2, None), Check::MaxLength(5, None)],
    );
    object(vec![
        ("id", filled()),
        ("question", filled()),
        ("why", filled()),
        ("options", options),
    ])
}

fn amendment_changes(proposal: &Value, issues: &mut Vec<Issue>) {
    let said = ["title", "body", "acceptance_criteria", "priority"];
    if said.iter().all(|key| absent(proposal, key)) {
        let message =
            "an amendment must change at least one of title, body, acceptance_criteria or priority";
        issues.push(Issue::custom(Vec::new(), json!(message)));
    }
}

fn reorder_changes(proposal: &Value, issues: &mut Vec<Issue>) {
    if count(proposal, "add_depends_on") == 0 && count(proposal, "remove_depends_on") == 0 {
        let message = "a reorder must add or remove at least one dependency";
        issues.push(Issue::custom(Vec::new(), json!(message)));
    }
}

/// `DiscussionProposalSchema`.
fn discussion_proposal() -> Z {
    let pipeline = || trimmed().optional();
    let reviewers = || list(text()).optional();
    let criteria = || array(filled(), vec![Check::MinLength(1, None)]);
    let keys = || list(item_key_schema()).default(|| json!([]));
    Z::Discriminated(
        "action",
        vec![
            object(vec![
                ("action", Z::Literal("new_feature")),
                ("pipeline", pipeline()),
                ("title", filled()),
                ("understanding", filled()),
                (
                    "decisions",
                    list(object(vec![("topic", filled()), ("decision", filled())]))
                        .default(|| json!([])),
                ),
                ("priority", whole().optional()),
                ("reference", text().optional()),
                ("reviewers", reviewers()),
                (
                    "stories",
                    array(planned_story(), vec![Check::MinLength(1, None)]),
                ),
            ]),
            object(vec![
                ("action", Z::Literal("new_story")),
                ("parent", item_key_schema().optional()),
                ("pipeline", pipeline()),
                ("title", filled()),
                ("body", text()),
                ("priority", whole().optional()),
                ("reference", text().optional()),
                ("reviewers", reviewers()),
                ("acceptance_criteria", criteria()),
                ("depends_on", keys()),
                ("touches", list(touched_path()).default(|| json!([]))),
                ("repository", text().optional()),
                ("base_branch", text().optional()),
                ("existing_branch", text().optional()),
            ]),
            object(vec![
                ("action", Z::Literal("new_bug")),
                ("parent", item_key_schema().optional()),
                ("pipeline", pipeline()),
                ("title", filled()),
                ("body", text()),
                ("priority", whole().optional()),
                ("reference", text().optional()),
                ("reviewers", reviewers()),
                ("steps_to_reproduce", filled()),
                ("expected", filled()),
                ("actual", filled()),
                ("environment", filled()),
                ("acceptance_criteria", list(filled()).default(|| json!([]))),
                ("repository", text().optional()),
            ]),
            refined(
                vec![
                    ("action", Z::Literal("amend")),
                    ("item", item_key_schema()),
                    ("why", filled()),
                    ("title", filled().optional()),
                    ("body", text().optional()),
                    ("acceptance_criteria", criteria().optional()),
                    ("priority", whole().optional()),
                ],
                vec![amendment_changes],
            ),
            refined(
                vec![
                    ("action", Z::Literal("reorder")),
                    ("item", item_key_schema()),
                    ("add_depends_on", keys()),
                    ("remove_depends_on", keys()),
                    ("why", filled()),
                ],
                vec![reorder_changes],
            ),
        ],
    )
}

// ── packages/core/src/schemas/moduleChange.ts ───────────────────────────────────────────────

// recorded-literal: the constant CHANGE_TWICE from @eo/core
const CHANGE_TWICE: &str = concat!(
    "give the change either inline as `change` or by reference as `changeProposalId`, not both — set the other to null. ",
    "A change prepared with module_change_freeze is named by its proposal id alone",
);

/// `AssistModuleChangeSchema`.
fn assist_module_change() -> Z {
    object(vec![
        ("summary", filled()),
        ("code", filled()),
        (
            "manifest",
            module_manifest().nullable().default(|| Value::Null),
        ),
        ("moduleId", filled()),
        ("tests", list(module_test_case()).default(|| json!([]))),
        ("removeTests", list(filled()).default(|| json!([]))),
    ])
}

// ── packages/core/src/schemas/assistTrial.ts ────────────────────────────────────────────────

// recorded-literal: the constant MAX_TRIAL_TEST_ITEMS from @eo/core
const MAX_TRIAL_TEST_ITEMS: usize = 6;

/// `AssistTrialPlanSchema`.
fn assist_trial_plan() -> Z {
    let null = || Value::Null;
    let item = object(vec![
        ("key", trimmed()),
        ("title", trimmed()),
        ("body", text().nullable().default(null)),
        ("type", filled().nullable().default(null)),
        ("workspaceId", filled().nullable().default(null)),
        (
            "expected",
            object(vec![
                ("stepId", filled()),
                ("criteria", text().nullable().default(null)),
            ]),
        ),
    ]);
    let mock = object(vec![
        ("item", filled()),
        ("resultKey", filled()),
        ("output", text()),
    ]);
    let step = object(vec![
        ("stepId", filled()),
        ("mode", Z::Enum(&["real", "redirected", "mocked"])),
        ("reason", trimmed()),
        ("mocks", list(mock).default(|| json!([]))),
    ]);
    let bounds = vec![
        Check::MinLength(1, None),
        Check::MaxLength(MAX_TRIAL_TEST_ITEMS, None),
    ];
    refined(
        vec![
            ("items", array(item, bounds)),
            ("steps", list(step).default(|| json!([]))),
        ],
        vec![trial_plan_shape],
    )
}

/// `"a", "b"`: each key quoted, joined with ", ".
fn quoted_list(keys: &[Vec<u16>]) -> Vec<u16> {
    let mut out = Sentence::default();
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            out = out.s(", ");
        }
        out = out.q(key);
    }
    out.0
}

/// `trialPlanShapeProblems`, as `AssistTrialPlanSchema`'s refinement adds them.
fn trial_plan_shape(plan: &Value, issues: &mut Vec<Issue>) {
    let mut problems = Vec::new();
    let mut keys = Seen::default();
    for item in items(plan, "items") {
        let key = units(item, "key");
        if keys.has(&key) {
            let message = Sentence::new("The test item ")
                .q(&key)
                .s(" is listed twice; give each test item a key of its own.");
            problems.push(message.value());
        }
        keys.add(key);
    }
    let mut planned = Seen::default();
    for step in items(plan, "steps") {
        let id = units(step, "stepId");
        if planned.has(&id) {
            let message = Sentence::new("The step ")
                .q(&id)
                .s(" is planned twice; give each step one mode.");
            problems.push(message.value());
        }
        planned.add(id.clone());
        let mode = units(step, "mode");
        if !"mocked".encode_utf16().eq(mode.iter().copied()) {
            if count(step, "mocks") > 0 {
                let message = Sentence::new("")
                    .q(&id)
                    .s(" is ")
                    .u(&mode)
                    .s(", so it reports what it really reports: only a mocked step names results in `mocks`.");
                problems.push(message.value());
            }
            continue;
        }
        let mut mocked = Seen::default();
        for mock in items(step, "mocks") {
            let item = units(mock, "item");
            if !keys.has(&item) {
                let message = Sentence::new("")
                    .q(&id)
                    .s(" names a result for ")
                    .q(&item)
                    .s(", which is not one of the plan's test items.");
                problems.push(message.value());
            }
            if mocked.has(&item) {
                let message = Sentence::new("")
                    .q(&id)
                    .s(" names two results for ")
                    .q(&item)
                    .s(".");
                problems.push(message.value());
            }
            mocked.add(item);
        }
        let missing: Vec<Vec<u16>> = keys.0.iter().filter(|k| !mocked.has(k)).cloned().collect();
        if !missing.is_empty() {
            let message = Sentence::new("")
                .q(&id)
                .s(" is mocked and names no result for ")
                .u(&quoted_list(&missing))
                .s("; a mocked step reports a result for every test item.");
            problems.push(message.value());
        }
    }
    issues.extend(problems.into_iter().map(Issue::custom_here));
}

/// Port of `trialPlanProblems` (`packages/core/src/schemas/assistTrial.ts:146`), on a parsed
/// draft and plan, its sentences in code units.
fn trial_plan_problems(draft: &Value, plan: &Value) -> Vec<Value> {
    let mut problems = Vec::new();
    let draft_steps = items(draft, "steps");
    // `new Map(draft.steps.map((step) => [step.id, step]))`: a later step wins its id.
    let step_of = |id: &[u16]| draft_steps.iter().rev().find(|s| units(s, "id") == id);
    for item in items(plan, "items") {
        let expected = field(item, "expected")
            .map(|e| units(e, "stepId"))
            .unwrap_or_default();
        if step_of(&expected).is_none() {
            let message = Sentence::new("The test item ")
                .q(&units(item, "key"))
                .s(" is expected to end on ")
                .q(&expected)
                .s(", which is not a step of the draft.");
            problems.push(message.value());
        }
    }
    let mut planned = Seen::default();
    for entry in items(plan, "steps") {
        planned.add(units(entry, "stepId"));
    }
    for entry in items(plan, "steps") {
        let id = units(entry, "stepId");
        let Some(step) = step_of(&id) else {
            let message = Sentence::new("The trial plan gives a mode to ")
                .q(&id)
                .s(", which is not a step of the draft.");
            problems.push(message.value());
            continue;
        };
        let mode = units(entry, "mode");
        let is = |word: &str| word.encode_utf16().eq(mode.iter().copied());
        let terminal = field(step, "isTerminal").and_then(Value::as_bool) == Some(true);
        let person = units(step, "type") == "user".encode_utf16().collect::<Vec<_>>();
        let name = units(step, "name");
        if !is("real") && (person || terminal) {
            let what = if terminal {
                "is where work ends"
            } else {
                "is a person's step"
            };
            let message = Sentence::new("")
                .q(&name)
                .s(" ")
                .s(what)
                .s(" and runs nothing, so it cannot be ")
                .u(&mode)
                .s("; plan it as real.");
            problems.push(message.value());
        }
        if !is("mocked") {
            continue;
        }
        let step_id = units(step, "id");
        let declared: Vec<Vec<u16>> = items(draft, "routes")
            .iter()
            .filter(|route| units(route, "fromStepId") == step_id)
            .map(|route| units(route, "resultKey"))
            .collect();
        for mock in items(entry, "mocks") {
            let result = units(mock, "resultKey");
            if declared.contains(&result) {
                continue;
            }
            let tail = if declared.is_empty() {
                Sentence::new(" — it has no route out of it.")
            } else {
                Sentence::new(" — it declares ")
                    .u(&quoted_list(&declared))
                    .s(".")
            };
            let message = Sentence::new("")
                .q(&name)
                .s(" is mocked to report ")
                .q(&result)
                .s(" for ")
                .q(&units(mock, "item"))
                .s(", which it does not declare")
                .u(&tail.0);
            problems.push(message.value());
        }
    }
    for step in draft_steps {
        let terminal = field(step, "isTerminal").and_then(Value::as_bool) == Some(true);
        let person = units(step, "type") == "user".encode_utf16().collect::<Vec<_>>();
        if person || terminal || planned.has(&units(step, "id")) {
            continue;
        }
        let message = Sentence::new("").q(&units(step, "name")).s(
            " runs something and the trial plan gives it no mode; say whether it runs real, redirected or mocked, and why.",
        );
        problems.push(message.value());
    }
    problems
}

// ── packages/core/src/schemas/assistCard.ts ─────────────────────────────────────────────────

// recorded-literal: the constant KEEP_PIPELINE_CARD_KIND from @eo/core
const KEEP_PIPELINE_CARD_KIND: &str = "pipelineKeepMine";
// recorded-literal: the constant TRIAL_PUBLISH_CARD_KIND from @eo/core
const TRIAL_PUBLISH_CARD_KIND: &str = "trialPublish";
// recorded-literal: the constant WEBHOOK_UNATTENDED_CARD_KIND from @eo/core
const WEBHOOK_UNATTENDED_CARD_KIND: &str = "pipelineWebhookUnattended";
// recorded-literal: the constant JOB_CARD_CLEAR from @eo/core
const JOB_CARD_CLEAR: &str = "none";
// recorded-literal: the constant MIN_WATCH_INTERVAL_MINUTES from @eo/core
const MIN_WATCH_INTERVAL_MINUTES: f64 = 1.0;
// recorded-literal: the constant ASSIST_CARD_KINDS from @eo/core
const ASSIST_CARD_KINDS: [&str; 19] = [
    "pipelineExport",
    "pipelineImport",
    "pipelineDelete",
    "pipelineDiscardEdits",
    "pipelineWebhookUnattended",
    "stepSecret",
    "stepVariable",
    "itemTypeCreate",
    "itemTypeUpdate",
    "itemTypeDelete",
    "pipelineKeepMine",
    "trialPublish",
    "jobCreate",
    "jobUpdate",
    "jobDelete",
    "jobWebhook",
    "cliToolAdd",
    "cliToolAttach",
    "cliToolsAssign",
];

/// `JobScheduleSchema` (`schemas/jobs.ts`).
fn job_schedule() -> Z {
    let within = |max: f64| number(vec![Check::Int, Check::AtLeast(0.0), Check::AtMost(max)]);
    Z::Discriminated(
        "kind",
        vec![
            object(vec![
                ("kind", Z::Literal("daily")),
                ("hour", within(23.0)),
                ("minute", within(59.0)),
            ]),
            object(vec![
                ("kind", Z::Literal("weekly")),
                ("weekday", within(6.0)),
                ("hour", within(23.0)),
                ("minute", within(59.0)),
            ]),
            object(vec![("kind", Z::Literal("cron")), ("expression", filled())]),
        ],
    )
}

/// `JOB_CARD_TRIGGERS`.
fn job_card_triggers() -> Vec<Z> {
    vec![
        object(vec![("kind", Z::Literal("manual"))]),
        object(vec![
            ("kind", Z::Literal("schedule")),
            ("schedule", job_schedule()),
            ("timeZone", filled()),
            ("catchUpWithinMinutes", whole().nullable()),
        ]),
        object(vec![
            ("kind", Z::Literal("watch")),
            ("moduleId", filled()),
            ("inputs", step_inputs()),
            (
                "everyMinutes",
                number(vec![Check::Int, Check::AtLeast(MIN_WATCH_INTERVAL_MINUTES)]),
            ),
            ("waitWhileOpen", Z::Bool),
        ]),
    ]
}

/// `JobCardTriggerSchema`.
fn job_card_trigger() -> Z {
    Z::Discriminated("kind", job_card_triggers())
}

/// `WebhookMappingSchema` (`webhook.ts`).
fn webhook_mapping() -> Z {
    let null = || Value::Null;
    object(vec![
        ("title", text().nullable().default(null)),
        ("body", text().nullable().default(null)),
        ("eventKey", text().nullable().default(null)),
        ("spec", record(text(), text()).default(|| json!({}))),
    ])
}

/// `JobCardTriggerEditSchema`.
fn job_card_trigger_edit() -> Z {
    let mut options = job_card_triggers();
    options.push(object(vec![
        ("kind", Z::Literal("webhook")),
        ("mapping", webhook_mapping()),
    ]));
    Z::Discriminated("kind", options)
}

/// `JobCardTemplateSchema`.
fn job_card_template() -> Z {
    object(vec![
        ("type", filled()),
        ("title", filled()),
        ("body", text().nullable()),
    ])
}

/// `JobWebhookCardActionSchema`.
fn job_webhook_card_action() -> Z {
    Z::Enum(&["regenerateSecret", "testEvent"])
}

/// `SpecFieldDraftSchema` (`itemTypeAuthoring.ts`).
fn spec_field_draft() -> Z {
    object(vec![
        ("name", filled()),
        (
            "kind",
            Z::Enum(&["string", "number", "boolean", "string list"]),
        ),
        ("required", Z::Bool),
    ])
}

/// `JobRunsOnSchema` (`placement.ts`).
fn job_runs_on() -> Z {
    Z::Enum(&["device", "server"])
}

/// `CliToolsAssignCardSchema`'s refinement.
fn cli_tools_assign_problems(card: &Value, issues: &mut Vec<Issue>) {
    let (add, agents) = (items(card, "add"), items(card, "agents"));
    if add.is_empty() && agents.is_empty() {
        let message = "a `cliToolsAssign` card adds at least one CLI or names at least one agent";
        issues.push(Issue::custom(vec![json!("agents")], json!(message)));
    }
    let mut commands = Seen::default();
    for (index, entry) in add.iter().enumerate() {
        let command = trim(&units(entry, "command")).to_vec();
        if commands.has(&command) {
            let message = Sentence::new("`")
                .u(&command)
                .s("` is added twice: add each program once");
            let path = vec![json!("add"), json!(index), json!("command")];
            issues.push(Issue::custom(path, message.value()));
        }
        commands.add(command);
    }
    let mut named = Seen::default();
    for (index, entry) in agents.iter().enumerate() {
        let agent = units(entry, "agentId");
        if named.has(&agent) {
            let message = Sentence::new("the agent ")
                .q(&agent)
                .s(" is named twice: put all of its CLIs in one entry");
            let path = vec![json!("agents"), json!(index), json!("agentId")];
            issues.push(Issue::custom(path, message.value()));
        }
        named.add(agent.clone());
        let (give, take) = (items(entry, "give"), items(entry, "take"));
        if give.is_empty() && take.is_empty() {
            let message = Sentence::new("the agent ").q(&agent).s(
                " is given nothing and loses nothing: name a CLI in `give` or `take`, or leave the agent out",
            );
            issues.push(Issue::custom(
                vec![json!("agents"), json!(index)],
                message.value(),
            ));
        }
        let mut given = Seen::default();
        for cli in give {
            given.add(units_of(cli).unwrap_or_default());
        }
        for cli in take {
            let cli = units_of(cli).unwrap_or_default();
            if given.has(&cli) {
                let message = Sentence::new("")
                    .q(&cli)
                    .s(" is both given to and taken from the agent ")
                    .q(&agent)
                    .s(": keep it in one of the two");
                let path = vec![json!("agents"), json!(index), json!("take")];
                issues.push(Issue::custom(path, message.value()));
            }
        }
        for clis in [give, take] {
            let mut distinct = Seen::default();
            for cli in clis {
                distinct.add(units_of(cli).unwrap_or_default());
            }
            if distinct.0.len() != clis.len() {
                let message = Sentence::new("the agent ")
                    .q(&agent)
                    .s(" names a CLI twice");
                issues.push(Issue::custom(
                    vec![json!("agents"), json!(index)],
                    message.value(),
                ));
            }
        }
    }
}

/// `CliToolsAssignCardSchema`.
fn cli_tools_assign_card() -> Z {
    let add = object(vec![
        ("name", filled()),
        ("command", filled()),
        ("description", text()),
    ]);
    let agent = object(vec![
        ("agentId", filled()),
        ("give", list(filled())),
        ("take", list(filled())),
    ]);
    refined(
        vec![
            ("kind", Z::Literal("cliToolsAssign")),
            ("add", list(add)),
            ("agents", list(agent)),
        ],
        vec![cli_tools_assign_problems],
    )
}

/// `AssistCardSchema`.
fn assist_card() -> Z {
    let id = |key: &'static str| (key, filled());
    let card = |kind: &'static str, mut rest: Vec<(&'static str, Z)>| {
        rest.insert(0, ("kind", Z::Literal(kind)));
        object(rest)
    };
    let set_or_clear = || Z::Enum(&["set", "clear"]);
    let or_clear = |min: f64| {
        Z::Union(vec![
            number(vec![Check::Int, Check::AtLeast(min)]),
            Z::Literal(JOB_CARD_CLEAR),
        ])
        .nullable()
    };
    Z::Discriminated(
        "kind",
        vec![
            card("pipelineExport", vec![id("pipelineId")]),
            card("pipelineImport", vec![id("attachmentId")]),
            card("pipelineDelete", vec![id("pipelineId")]),
            card("pipelineDiscardEdits", vec![id("pipelineId")]),
            card(
                WEBHOOK_UNATTENDED_CARD_KIND,
                vec![id("pipelineId"), ("unattended", Z::Bool)],
            ),
            card(
                "stepSecret",
                vec![id("stepId"), id("name"), ("action", set_or_clear())],
            ),
            card(
                "stepVariable",
                vec![id("stepId"), id("name"), ("action", set_or_clear())],
            ),
            card(
                "itemTypeCreate",
                vec![
                    id("projectId"),
                    id("label"),
                    id("plural"),
                    ("container", Z::Bool),
                    ("fields", list(spec_field_draft())),
                ],
            ),
            card(
                "itemTypeUpdate",
                vec![
                    id("itemTypeId"),
                    ("label", filled().nullable()),
                    ("plural", filled().nullable()),
                    ("container", Z::Bool.nullable()),
                    ("fields", list(spec_field_draft()).nullable()),
                ],
            ),
            card("itemTypeDelete", vec![id("itemTypeId")]),
            card(
                "jobCreate",
                vec![
                    id("projectId"),
                    id("name"),
                    ("trigger", job_card_trigger()),
                    id("pipelineId"),
                    ("template", job_card_template()),
                    ("budgetPerOccurrenceCents", whole().nullable()),
                    (
                        "maxItemsPerHour",
                        number(vec![Check::Int, Check::AtLeast(1.0)]).nullable(),
                    ),
                    ("runsOn", job_runs_on().nullable()),
                    ("workspaceId", filled().nullable().default(|| Value::Null)),
                ],
            ),
            card(
                "jobUpdate",
                vec![
                    id("jobId"),
                    ("name", filled().nullable()),
                    ("trigger", job_card_trigger_edit().nullable()),
                    ("pipelineId", filled().nullable()),
                    ("template", job_card_template().nullable()),
                    ("budgetPerOccurrenceCents", or_clear(0.0)),
                    ("maxItemsPerHour", or_clear(1.0)),
                    ("runsOn", job_runs_on().nullable()),
                    (
                        "workspaceId",
                        Z::Union(vec![filled(), Z::Literal(JOB_CARD_CLEAR)])
                            .nullable()
                            .default(|| Value::Null),
                    ),
                ],
            ),
            card("jobDelete", vec![id("jobId")]),
            card(
                "jobWebhook",
                vec![id("jobId"), ("action", job_webhook_card_action())],
            ),
            card(
                "cliToolAdd",
                vec![id("name"), id("command"), ("description", text())],
            ),
            card(
                "cliToolAttach",
                vec![id("agentId"), id("cliToolId"), ("attached", Z::Bool)],
            ),
            cli_tools_assign_card(),
            card(KEEP_PIPELINE_CARD_KIND, vec![id("pipelineId")]),
            card(TRIAL_PUBLISH_CARD_KIND, vec![]),
        ],
    )
}

/// `AssistCardViewSchema`.
fn assist_card_view() -> Z {
    object(vec![
        ("index", whole()),
        ("kind", Z::Enum(&ASSIST_CARD_KINDS)),
        (
            "outcome",
            object(vec![("done", Z::Bool), ("said", text())]).nullable(),
        ),
    ])
}

// ── packages/core/src/schemas/assist.ts ─────────────────────────────────────────────────────

// recorded-literal: the constant MAX_ASSIST_CARDS from @eo/core
const MAX_ASSIST_CARDS: usize = 20;
// recorded-literal: the constant DEFAULT_TIME_LIMIT from @eo/core
const DEFAULT_TIME_LIMIT: &str = "default";
// recorded-literal: the constant RUNS_ONCE from @eo/core
const RUNS_ONCE: &str = "off";
// recorded-literal: the constant NO_TRAVERSAL_LIMIT from @eo/core
const NO_TRAVERSAL_LIMIT: &str = "none";

/// `StepWatchSchema` (`watch.ts`).
fn step_watch() -> Z {
    object(vec![
        ("everyMinutes", number(vec![])),
        ("giveUpAfterHours", number(vec![]).default(|| json!(168))),
        ("neverGivesUp", Z::Bool.optional()),
    ])
}

/// `AssistDraftStepSchema`.
fn assist_draft_step() -> Z {
    let mut shape = draft_step_shape();
    shape.extend([
        (
            "timeoutMs",
            Z::Union(vec![positive_int(), Z::Literal(DEFAULT_TIME_LIMIT)]).optional(),
        ),
        ("inputs", step_inputs().optional()),
        (
            "watch",
            Z::Union(vec![step_watch(), Z::Literal(RUNS_ONCE)]).optional(),
        ),
        ("workspaceId", filled().optional()),
        ("workspaceMode", Z::Enum(&["isolated", "read"]).optional()),
    ]);
    object(shape)
}

/// `AssistDraftRouteSchema`.
fn assist_draft_route() -> Z {
    let mut shape = draft_route_shape();
    shape.extend([
        ("requiresComment", Z::Bool.optional()),
        (
            "traversalLimit",
            Z::Union(vec![
                number(vec![Check::Int]),
                Z::Literal(NO_TRAVERSAL_LIMIT),
            ])
            .optional(),
        ),
    ]);
    object(shape)
}

fn one_target(target: &Value, issues: &mut Vec<Issue>) {
    if absent(target, "pipelineId") == absent(target, "newPipeline") {
        let message = "a draft's target names an existing pipeline by `pipelineId` or a new one by `newPipeline` — exactly one of the two";
        issues.push(Issue::custom(Vec::new(), json!(message)));
    }
}

/// `AssistDraftTargetSchema`.
fn assist_draft_target() -> Z {
    refined(
        vec![
            ("pipelineId", filled().optional()),
            ("newPipeline", trimmed().optional()),
        ],
        vec![one_target],
    )
}

/// `AssistDraftSchema`.
fn assist_draft() -> Z {
    let steps = array(assist_draft_step(), vec![Check::MinLength(1, None)]);
    let routes = list(assist_draft_route()).default(|| json!([]));
    object(pipeline_draft_shape(
        steps,
        routes,
        vec![
            ("target", assist_draft_target().optional()),
            (
                "icon",
                Z::Enum(&["square-stack", "boxes", "database", "monitor", "workflow"]).optional(),
            ),
            ("restoredFrom", positive_int().optional()),
            ("templateStepIds", record(filled(), filled()).optional()),
        ],
    ))
}

/// `AssistWaitingModuleSchema`.
fn assist_waiting_module() -> Z {
    object(vec![
        ("id", text().nullable()),
        ("slug", text()),
        ("name", text()),
        ("state", Z::Enum(&["unapproved", "gone"])),
    ])
}

const ASK_OR_PROPOSE: &str = "a turn either asks or proposes — a proposal built on unanswered questions is a guess with a button on it";
const ACTIONS_NEED_DRAFT: &str = concat!(
    "`actions` are the definitions a `draft`'s steps rely on, and are written when that draft is published; without a draft there is nothing to publish them with. ",
    "Return the draft beside them, or save a definition on its own through the `eo_admin` server",
);
const CHANGE_ALONE: &str = "a `change` to a module that exists comes on its own: no `draft` and no `modules` in the same reply. Return the change, and propose the draft or the new module once the person has applied it";
const ALTERNATIVES_NEED_DRAFT: &str = "`alternatives` are other drafts offered beside `draft`; without a `draft` there is nothing for them to be alternatives to. Put the recommended one in `draft`";
const ALTERNATIVES_ALONE: &str = "`alternatives` come with no `modules` and no `actions`: those are saved with one draft, and alternative drafts cannot share them. Propose the one draft that needs them on its own";
const SAME_TARGET: &str = "every one of `alternatives` is for the pipeline `draft` is for: give each the same `target` as `draft`";
const TRIAL_NEEDS_DRAFT: &str = "`trial` is how a `draft` is tested; without a draft there is nothing to test. Return the draft beside it, or ask the person first";
const TRIAL_ONE_DRAFT: &str = "a `trial` comes with one `draft` and no `alternatives`: the person approves one design. Settle which draft first, then plan its test";

/// A refinement of the output, with the path and sentence it fails with.
fn refuse(issues: &mut Vec<Issue>, holds: bool, path: &[&str], message: &str) {
    if !holds {
        let path = path.iter().map(|p| json!(p)).collect();
        issues.push(Issue::custom(path, json!(message)));
    }
}

fn asks_or_proposes(o: &Value, issues: &mut Vec<Issue>) {
    let holds = count(o, "questions") == 0
        || (count(o, "proposals") == 0
            && absent(o, "draft")
            && count(o, "modules") == 0
            && count(o, "actions") == 0
            && is_null(o, "change")
            && is_null(o, "changeProposalId")
            && count(o, "cards") == 0);
    refuse(issues, holds, &[], ASK_OR_PROPOSE);
}

fn actions_with_draft(o: &Value, issues: &mut Vec<Issue>) {
    let holds = !absent(o, "draft") || count(o, "actions") == 0;
    refuse(issues, holds, &["actions"], ACTIONS_NEED_DRAFT);
}

fn change_once(o: &Value, issues: &mut Vec<Issue>) {
    let holds = is_null(o, "change") || is_null(o, "changeProposalId");
    refuse(issues, holds, &["changeProposalId"], CHANGE_TWICE);
}

fn change_alone(o: &Value, issues: &mut Vec<Issue>) {
    let holds = (is_null(o, "change") && is_null(o, "changeProposalId"))
        || (absent(o, "draft") && count(o, "modules") == 0);
    refuse(issues, holds, &["change"], CHANGE_ALONE);
}

fn cards_alone(o: &Value, issues: &mut Vec<Issue>) {
    let rest_empty = count(o, "modules") == 0
        && is_null(o, "change")
        && is_null(o, "changeProposalId")
        && count(o, "proposals") == 0;
    let cards = items(o, "cards");
    let keep = cards.len() == 1
        && cards
            .first()
            .is_some_and(|c| Js::opt(field(c, "kind")).is_str(KEEP_PIPELINE_CARD_KIND));
    let holds = cards.is_empty() || (absent(o, "draft") && rest_empty) || (keep && rest_empty);
    let message = format!(
        "{}{}",
        "`cards` come on their own: no `draft`, `modules`, `change` or `proposals` in the same reply. Return the cards, and propose the rest once the person has pressed them. ",
        format_args!(
            "The one exception is a lone `{KEEP_PIPELINE_CARD_KIND}` card, which may come beside the drafts that resolve a held template update"
        ),
    );
    refuse(issues, holds, &["cards"], &message);
}

fn alternatives_with_draft(o: &Value, issues: &mut Vec<Issue>) {
    let holds = count(o, "alternatives") == 0 || !absent(o, "draft");
    refuse(issues, holds, &["alternatives"], ALTERNATIVES_NEED_DRAFT);
}

fn alternatives_alone(o: &Value, issues: &mut Vec<Issue>) {
    let holds =
        count(o, "alternatives") == 0 || (count(o, "modules") == 0 && count(o, "actions") == 0);
    refuse(issues, holds, &["alternatives"], ALTERNATIVES_ALONE);
}

/// `sameTarget(a, b)`: `JSON.stringify(a ?? null) === JSON.stringify(b ?? null)`, on targets
/// as the schema parsed them — a key whose value is `undefined` is not written.
fn same_target(a: Option<&Value>, b: Option<&Value>) -> bool {
    let written = |t: Option<&Value>| {
        t.and_then(Value::as_object).map(|o| {
            o.iter()
                .filter(|(_, v)| !Js::of(v).is_undefined())
                .map(|(k, v)| (k.clone(), units_of(v)))
                .collect::<Vec<_>>()
        })
    };
    written(a) == written(b)
}

fn alternatives_same_target(o: &Value, issues: &mut Vec<Issue>) {
    let target = field(o, "draft").and_then(|d| field(d, "target"));
    let holds = items(o, "alternatives")
        .iter()
        .all(|alt| same_target(field(alt, "target"), target));
    refuse(issues, holds, &["alternatives"], SAME_TARGET);
}

/// The output's `superRefine`: a trial plan is a plan of one draft (EO-587).
fn trial_of_draft(o: &Value, issues: &mut Vec<Issue>) {
    let Some(trial) = field(o, "trial").filter(|t| !t.is_null()) else {
        return;
    };
    let Some(draft) = field(o, "draft") else {
        issues.push(Issue::custom(
            vec![json!("trial")],
            json!(TRIAL_NEEDS_DRAFT),
        ));
        return;
    };
    if count(o, "alternatives") > 0 {
        issues.push(Issue::custom(vec![json!("trial")], json!(TRIAL_ONE_DRAFT)));
    }
    for problem in trial_plan_problems(draft, trial) {
        issues.push(Issue::custom(vec![json!("trial")], problem));
    }
}

/// `AssistOutputShapeSchema`.
fn assist_output_shape() -> Z {
    let null = || Value::Null;
    let cards = array(
        assist_card(),
        vec![Check::MaxLength(
            MAX_ASSIST_CARDS,
            Some(CARDS_MESSAGE.as_str()),
        )],
    );
    refined(
        vec![
            ("message", filled()),
            (
                "questions",
                array(discussion_question(), vec![Check::MaxLength(6, None)]).default(|| json!([])),
            ),
            ("draft", assist_draft().optional()),
            (
                "alternatives",
                array(assist_draft(), vec![Check::MaxLength(2, None)]).optional(),
            ),
            ("modules", list(proposed_module()).optional()),
            ("actions", proposed_actions().optional()),
            (
                "proposals",
                list(discussion_proposal()).default(|| json!([])),
            ),
            ("change", assist_module_change().nullable().default(null)),
            ("changeProposalId", trimmed().nullable().default(null)),
            ("cards", cards.default(|| json!([]))),
            ("trial", assist_trial_plan().nullable().default(null)),
        ],
        vec![
            asks_or_proposes,
            actions_with_draft,
            change_once,
            change_alone,
            cards_alone,
            alternatives_with_draft,
            alternatives_alone,
            alternatives_same_target,
            trial_of_draft,
        ],
    )
}

/// The sentence `cards` over `MAX_ASSIST_CARDS` is refused with.
static CARDS_MESSAGE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "at most {MAX_ASSIST_CARDS} `cards` in one reply. Return the first {MAX_ASSIST_CARDS}, and offer the rest once the person has pressed these"
    )
});

/// `cardsForCard`: a result stored before EO-862 says `card`, one card or null, and is read as
/// `cards`, a list of that one or none. A result that already says `cards` keeps them.
fn cards_for_card(value: Value) -> Value {
    let object = matches!(Js::of(&value).kind(), Kind::Object(o) if o.contains_key("card"));
    let Value::Object(mut fields) = value else {
        return value;
    };
    if !object {
        return Value::Object(fields);
    }
    let card = fields.shift_remove("card").unwrap_or_else(undefined);
    if fields.contains_key("cards") {
        return Value::Object(fields);
    }
    let cards = if Js::of(&card).is_nullish() {
        json!([])
    } else {
        json!([card])
    };
    fields.insert("cards".into(), cards);
    Value::Object(fields)
}

// ── The unit: safeParse.ts ──────────────────────────────────────────────────────────────────

/// Port of `assistOutputSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:35`):
/// `AssistOutputSchema.safeParse(value)`, `cardsForCard` first.
pub fn assist_output_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_output_shape(), cards_for_card(value)))
}

/// Port of `assistDraftSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:40`).
pub fn assist_draft_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_draft(), value))
}

/// Port of `assistWaitingModuleSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:45`).
pub fn assist_waiting_module_safe_parse(
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_waiting_module(), value))
}

/// Port of `assistModuleChangeSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:50`).
pub fn assist_module_change_safe_parse(
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_module_change(), value))
}

/// Port of `assistCardSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:55`).
pub fn assist_card_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_card(), value))
}

/// Port of `cliToolsAssignCardSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:60`).
pub fn cli_tools_assign_card_safe_parse(
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&cli_tools_assign_card(), value))
}

/// Port of `jobCardTriggerSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:65`).
pub fn job_card_trigger_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&job_card_trigger(), value))
}

/// Port of `jobCardTriggerEditSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:70`).
pub fn job_card_trigger_edit_safe_parse(
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&job_card_trigger_edit(), value))
}

/// Port of `jobCardTemplateSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:75`).
pub fn job_card_template_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&job_card_template(), value))
}

/// Port of `jobWebhookCardActionSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:80`).
pub fn job_webhook_card_action_safe_parse(
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&job_webhook_card_action(), value))
}

/// Port of `assistCardViewSafeParse` (`rust/core-schemas-assist-rs/safeParse.ts:85`).
pub fn assist_card_view_safe_parse(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(safe_parse(&assist_card_view(), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(answer: Value) -> Vec<Value> {
        let out = assist_output_safe_parse(answer).unwrap();
        assert_eq!(out["success"], false, "{out}");
        out["issues"].as_array().cloned().unwrap()
    }

    fn keys(issue: &Value) -> Vec<&str> {
        issue
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn an_answer_parses_with_its_defaults_in_shape_order() {
        let out = assist_output_safe_parse(json!({ "extra": 1, "message": "Hi" })).unwrap();
        assert_eq!(out["success"], true);
        let data = out["data"].as_object().unwrap();
        let order: Vec<&str> = data.keys().map(String::as_str).collect();
        let want = [
            "message",
            "questions",
            "proposals",
            "change",
            "changeProposalId",
            "cards",
            "trial",
        ];
        assert_eq!(order, want);
        assert_eq!(data["cards"], json!([]));
        assert_eq!(data["change"], Value::Null);
        // A run stored before EO-862 says `card`.
        let legacy = json!({ "message": "m", "card": { "kind": "trialPublish" } });
        let out = assist_output_safe_parse(legacy).unwrap();
        assert_eq!(out["data"]["cards"], json!([{ "kind": "trialPublish" }]));
        let out = assist_output_safe_parse(json!({ "message": "m", "card": null })).unwrap();
        assert_eq!(out["data"]["cards"], json!([]));
        // A key present as `undefined` stays, as zod keeps it.
        let out =
            assist_output_safe_parse(json!({ "message": "m", "draft": undefined() })).unwrap();
        assert_eq!(out["data"]["draft"], undefined());
    }

    #[test]
    fn records_read_their_keys_in_js_order() {
        let step = json!({ "id": "s", "position": 0, "name": "S", "type": "agent", "entryAction": null,
            "instructionsSummary": null, "isTerminal": false, "planMode": false, "agent": null,
            "inputs": { "b": 1, "10": 2, "2": true, "__proto__": 3 } });
        let draft = json!({ "steps": [step], "entryStepId": "s", "rationale": "r" });
        let out = assist_draft_safe_parse(draft).unwrap();
        let inputs = out["data"]["steps"][0]["inputs"].as_object().unwrap();
        let order: Vec<&str> = inputs.keys().map(String::as_str).collect();
        assert_eq!(order, ["2", "10", "b"]);
    }

    #[test]
    fn an_array_over_its_max_is_refused_unread() {
        let cards: Vec<Value> = (0..21).map(|_| json!({ "kind": "nope" })).collect();
        let found = issues(json!({ "message": "m", "cards": cards }));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["maximum"], 20);
        assert_eq!(found[0]["message"], CARDS_MESSAGE.as_str());
        let options = json!(["a", "b", "c", "d", "e", "f"]);
        let question = json!({ "id": "q", "question": "?", "why": "w", "options": options });
        let found = issues(json!({ "message": "m", "questions": [question] }));
        assert_eq!(
            found[0]["message"],
            "Too big: expected array to have <=5 items"
        );
        assert_eq!(found[0]["path"], json!(["questions", 0, "options"]));
    }

    #[test]
    fn unions_answer_with_the_option_that_did_not_abort() {
        let route = |limit: Value| {
            json!({ "fromStepId": "a", "resultKey": "k", "label": "l", "tone": "info", "target": "b",
                "position": 0, "traversalLimit": limit })
        };
        let step = json!({ "id": "s", "position": 0, "name": "S", "type": "agent", "entryAction": null,
            "instructionsSummary": null, "isTerminal": false, "planMode": false, "agent": null });
        let draft = |limit| json!({ "steps": [step], "routes": [route(limit)], "entryStepId": "s", "rationale": "r" });
        let out = assist_draft_safe_parse(draft(json!(1e300))).unwrap();
        let found = out["issues"].as_array().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            keys(&found[0]),
            [
                "code",
                "maximum",
                "note",
                "origin",
                "inclusive",
                "path",
                "message"
            ]
        );
        let out = assist_draft_safe_parse(draft(json!(1.5))).unwrap();
        assert_eq!(out["issues"][0]["code"], "invalid_union");
        assert_eq!(out["issues"][0]["errors"][0][0]["expected"], "int");
        let out = assist_card_safe_parse(json!({ "kind": "nope" })).unwrap();
        let miss = &out["issues"][0];
        assert_eq!(miss["path"], json!(["kind"]));
        assert_eq!(miss["options"].as_array().map(Vec::len), Some(19));
        assert!(
            miss["message"]
                .as_str()
                .unwrap()
                .starts_with("Invalid discriminator value. Expected 'pipelineExport' | ")
        );
    }

    #[test]
    fn refinements_run_past_issues_that_do_not_abort() {
        let question = json!({ "id": "q", "question": "?", "why": "w", "options": ["a", "b"] });
        let found = issues(
            json!({ "message": "", "questions": [question], "cards": [{ "kind": "trialPublish" }] }),
        );
        let codes: Vec<&Value> = found.iter().map(|i| &i["code"]).collect();
        assert_eq!(codes, ["too_small", "custom"]);
        assert_eq!(found[1]["message"], ASK_OR_PROPOSE);
        // A type error aborts them.
        let found = issues(
            json!({ "message": 1, "questions": [question], "cards": [{ "kind": "trialPublish" }] }),
        );
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_module_without_tests_is_told_how_to_write_them() {
        let manifest = json!({ "name": "m", "description": "d", "results": ["done"] });
        let module = |tests: Option<Value>| {
            let mut m = json!({ "name": "m", "slug": "m", "description": "d", "code": "c", "manifest": manifest, "why": "w" });
            if let Some(tests) = tests {
                m["tests"] = tests;
            }
            m
        };
        let found = issues(
            json!({ "message": "m", "modules": [module(None), module(Some(Value::Null)), module(Some(json!([])))] }),
        );
        assert_eq!(found[0]["message"], PROPOSED_MODULE_NEEDS_TESTS);
        assert_eq!(
            found[1]["message"],
            "Invalid input: expected array, received null"
        );
        assert_eq!(found[2]["message"], PROPOSED_MODULE_NEEDS_TESTS);
    }

    #[test]
    fn a_proposed_action_says_what_its_draft_would_refuse() {
        let step = json!({ "id": "s", "position": 0, "name": "S", "type": "agent", "entryAction": null,
            "instructionsSummary": null, "isTerminal": false, "planMode": false, "agent": null });
        let draft = json!({ "steps": [step], "entryStepId": "s", "rationale": "r" });
        let fields = json!([{ "name": "x", "type": "string", "required": true }, { "name": "x", "type": "string", "required": true }]);
        let action = json!({ "role": " ", "action": "assist", "results": [], "fields": fields });
        let found = issues(json!({ "message": "m", "draft": draft, "actions": [action] }));
        assert_eq!(keys(&found[0]), ["code", "path", "message"]);
        assert_eq!(found[0]["path"], json!(["actions", 0, "fields"]));
        assert_eq!(keys(&found[1]), ["code", "message", "path"]);
        assert_eq!(
            found[1]["message"],
            "A definition needs the role it is defined for."
        );
        let last = found.last().unwrap()["message"].as_str().unwrap();
        assert!(last.ends_with("(items ## 1 and 0 are identical)"), "{last}");
    }

    #[test]
    fn a_trial_is_judged_against_its_draft() {
        let step = |id: &str, terminal: bool| {
            json!({ "id": id, "position": 0, "name": id, "type": "agent", "entryAction": null,
                "instructionsSummary": null, "isTerminal": terminal, "planMode": false, "agent": null })
        };
        let draft = json!({ "steps": [step("a", false), step("z", true)], "entryStepId": "a", "rationale": "r" });
        let trial = json!({ "items": [{ "key": "i", "title": "t", "expected": { "stepId": "nope" } }],
            "steps": [{ "stepId": "z", "mode": "mocked", "reason": "r" }] });
        let found = issues(json!({ "message": "m", "draft": draft, "trial": trial }));
        let said: Vec<&str> = found
            .iter()
            .map(|i| i["message"].as_str().unwrap())
            .collect();
        assert_eq!(
            said[0],
            "\"z\" is mocked and names no result for \"i\"; a mocked step reports a result for every test item."
        );
        assert_eq!(
            said[1],
            "The test item \"i\" is expected to end on \"nope\", which is not a step of the draft."
        );
        assert!(
            said[2]
                .starts_with("\"z\" is where work ends and runs nothing, so it cannot be mocked")
        );
        assert!(said[3].starts_with("\"a\" runs something and the trial plan gives it no mode"));
        assert_eq!(keys(&found[0]), ["code", "message", "path"]);
        assert_eq!(found[1]["path"], json!(["trial"]));
    }

    #[test]
    fn a_lone_surrogate_survives_into_a_sentence() {
        let lone = json!({ "$utf16": [0xd800] });
        let card = json!({ "kind": "cliToolsAssign", "add": [],
            "agents": [{ "agentId": lone, "give": [], "take": [] }] });
        let out = cli_tools_assign_card_safe_parse(card).unwrap();
        let message = &out["issues"][0]["message"];
        let mut want: Vec<u16> = "the agent \"".encode_utf16().collect();
        want.push(0xd800);
        want.extend("\" is given nothing".encode_utf16());
        let got = units_of(message).unwrap();
        assert_eq!(&got[..want.len()], want.as_slice());
    }
}
