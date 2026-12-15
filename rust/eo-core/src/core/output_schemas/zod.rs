//! A pack's zod schema read as zod 4 reads it (`zod@4.6.7`, `safeParse`), for the schemas whose
//! every part is one of the kinds below: what the result is, the issues zod reports in zod's
//! order and words, and the value `parse` hands back (a `z.object`'s own keys in its own order,
//! the rest dropped, defaults put in).
//!
//! The schema arrives as data. `apps/desktop/src/main/shell/ported.outputSchemas.test.ts` walks
//! the pack's zod schemas (`_zod.def`) and writes each one this file can read as a [`Node`]; a
//! schema with any other part (a refinement, a transform, a regex, a catchall, a union without a
//! discriminator) is written as none, and Node answers for it. So what is read here is what zod
//! checks, mechanically, rather than what its JSON Schema emission says it checks.
//!
//! Where a value takes zod somewhere this does not follow — an object carrying a `length`, which
//! zod's length checks read, or a key every object inherits — [`parse`] says so and the result is
//! Node's to read.

use serde_json::{Map, Value};

use super::{Issue, js_equal, js_number, js_object_insert, parsed_type};

/// A length check, in the order the schema declares it.
#[derive(Debug, Clone)]
pub enum Check {
    /// `.min(n)` (`min_length`).
    Min(f64),
    /// `.max(n)` (`max_length`).
    Max(f64),
    /// `.regex(pattern, message)` (W8 LA-1: the contract's payloads): the test standing for the
    /// pattern, and the message zod refuses with.
    Pattern(fn(&str) -> bool, &'static str),
    /// `.trim()`: an overwrite, in the checks' order.
    Trim,
    /// `.toUpperCase()`: an overwrite, in the checks' order.
    ToUpperCase,
}

/// Two patterns are the same check when they refuse with the same message (a function's address
/// says nothing).
impl PartialEq for Check {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Min(a), Self::Min(b)) | (Self::Max(a), Self::Max(b)) => a == b,
            (Self::Pattern(_, a), Self::Pattern(_, b)) => a == b,
            (Self::Trim, Self::Trim) | (Self::ToUpperCase, Self::ToUpperCase) => true,
            _ => false,
        }
    }
}

/// One part of a schema, as `_zod.def` names it.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// `z.object(shape)`: no catchall, so unknown keys are stripped.
    Object(Vec<(String, Node)>),
    String(Vec<Check>),
    Boolean,
    Literal(Vec<Value>),
    Enum(Vec<Value>),
    Array(Box<Node>, Vec<Check>),
    Optional(Box<Node>),
    Nullable(Box<Node>),
    Default(Box<Node>, Value),
    /// `z.discriminatedUnion(discriminator, options)`, each option an object whose discriminator
    /// is a literal.
    Union {
        discriminator: String,
        options: Vec<Node>,
    },
    /// `z.number()` with its checks in the schema's order (W8 C4a: the contract's payloads; a
    /// pack's output schemas never carry one, so the recorder writes none).
    Number(Vec<NumberCheck>),
    /// `z.record(z.string(), value)`.
    Record(Box<Node>),
    /// `z.record(z.string().<checks>, value)` (W8 LB-2: `TemplateStepIdsSchema`'s `min(1)` keys):
    /// a key the checks refuse is an `invalid_key` at that key, and neither it nor its value is
    /// kept.
    KeyedRecord(Vec<Check>, Box<Node>),
    /// `z.union(options)` with no discriminator: the first option with no issues.
    AnyOf(Vec<Node>),
    /// `z.unknown()`.
    Unknown,
    /// `z.looseObject(shape)` (W8 C7: a pack's item types): the shape's keys read as an object's
    /// are, then every other key of the input kept as written, in the input's order.
    Loose(Vec<(String, Node)>),
}

/// A number check, in the order the schema declares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumberCheck {
    /// `.int()`: a whole, safe integer; a fraction aborts what follows.
    Int,
    /// `.positive()`, `.gt(n)`.
    Gt(f64),
    /// `.nonnegative()`, `.min(n)`, `.gte(n)`.
    Gte(f64),
}

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// The names every plain object inherits: `key in input` is true of them on any object.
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

impl Node {
    /// The node the recorder wrote (`{ "k": kind, … }`), or why it is not one.
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let kind = value["k"].as_str().ok_or("a zod node names no kind")?;
        let inner = || Self::from_value(&value["inner"]).map(Box::new);
        let checks = || -> Result<Vec<Check>, String> {
            let listed = value["checks"].as_array().ok_or("no checks")?;
            listed
                .iter()
                .map(|check| match (check[0].as_str(), check[1].as_f64()) {
                    (Some("min"), Some(n)) => Ok(Check::Min(n)),
                    (Some("max"), Some(n)) => Ok(Check::Max(n)),
                    _ => Err(format!("an unknown check {check}")),
                })
                .collect()
        };
        let values = || {
            value["values"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("a {kind} with no values"))
        };
        Ok(match kind {
            "object" => Self::Object(
                value["shape"]
                    .as_array()
                    .ok_or("an object with no shape")?
                    .iter()
                    .map(|entry| {
                        let key = entry[0].as_str().ok_or("a key that is not a string")?;
                        if OBJECT_PROTOTYPE.contains(&key) {
                            return Err(format!("the key {key}, which every object has"));
                        }
                        Ok((key.to_owned(), Self::from_value(&entry[1])?))
                    })
                    .collect::<Result<_, String>>()?,
            ),
            "string" => Self::String(checks()?),
            "boolean" => Self::Boolean,
            "literal" => Self::Literal(values()?),
            "enum" => Self::Enum(values()?),
            "array" => Self::Array(Box::new(Self::from_value(&value["element"])?), checks()?),
            "optional" => Self::Optional(inner()?),
            "nullable" => Self::Nullable(inner()?),
            "default" => Self::Default(
                inner()?,
                value
                    .get("value")
                    .cloned()
                    .ok_or("a default with no value")?,
            ),
            "union" => {
                let discriminator = value["discriminator"]
                    .as_str()
                    .ok_or("a union with no discriminator")?
                    .to_owned();
                let options = value["options"]
                    .as_array()
                    .ok_or("a union with no options")?
                    .iter()
                    .map(Self::from_value)
                    .collect::<Result<Vec<_>, String>>()?;
                for option in &options {
                    if option.discriminator_values(&discriminator).is_none() {
                        return Err(format!("an option whose {discriminator} is not a literal"));
                    }
                }
                Self::Union {
                    discriminator,
                    options,
                }
            }
            other => return Err(format!("the kind {other}, which is not read here")),
        })
    }

    /// The literal values an option answers its discriminator with (`propValues`).
    fn discriminator_values(&self, discriminator: &str) -> Option<&[Value]> {
        let Self::Object(shape) = self else {
            return None;
        };
        match shape.iter().find(|(key, _)| key == discriminator) {
            Some((_, Self::Literal(values))) => Some(values),
            _ => None,
        }
    }

    /// `_zod.optin`.
    fn optin(&self) -> Option<Rung> {
        match self {
            Self::Default(..) => Some(Rung::Defaulted),
            Self::Optional(inner) => Some(if inner.optin() == Some(Rung::Defaulted) {
                Rung::Defaulted
            } else {
                Rung::Optional
            }),
            Self::Nullable(inner) => inner.optin(),
            Self::Unknown => Some(Rung::Optional),
            _ => None,
        }
    }

    /// `_zod.optout`.
    fn optout(&self) -> Option<Rung> {
        match self {
            Self::Optional(_) | Self::Unknown => Some(Rung::Optional),
            Self::Nullable(inner) => inner.optout(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rung {
    Optional,
    Defaulted,
}

/// zod took the value somewhere this does not follow: Node reads it.
#[derive(Debug, PartialEq, Eq)]
pub struct Unread;

/// `schema.safeParse(input)`: the parsed value, or zod's issues, or [`Unread`].
pub fn parse(schema: &Node, input: &Value) -> Result<Result<Value, Vec<Issue>>, Unread> {
    let payload = run(schema, Some(input))?;
    if payload.issues.is_empty() {
        // `undefined` is not a JSON value; no schema read here answers it for a JSON input.
        Ok(Ok(payload.value.ok_or(Unread)?))
    } else {
        Ok(Err(payload.issues))
    }
}

/// `schema.safeParse(input)` with what zod's payload holds either way (W8 C7: a schema whose
/// own refinement runs over the value where no issue before it aborts): the value read, and the
/// issues in zod's order, none where it parses.
pub fn parse_keeping(schema: &Node, input: &Value) -> Result<(Option<Value>, Vec<Issue>), Unread> {
    let payload = run(schema, Some(input))?;
    Ok((payload.value, payload.issues))
}

/// `schema.safeParse(payload)` for a channel's payload, where `None` is no payload at all: the
/// parsed value, or the messages `handleIpcRequest` refuses it with, in zod's order.
pub fn parse_payload(
    schema: &Node,
    payload: Option<&Value>,
) -> Result<Result<Value, Vec<String>>, Unread> {
    let parsed = run(schema, payload)?;
    if parsed.issues.is_empty() {
        Ok(Ok(parsed.value.unwrap_or(Value::Null)))
    } else {
        Ok(Err(parsed
            .issues
            .into_iter()
            .map(|issue| issue.message)
            .collect()))
    }
}

/// `{ value, issues }`: `value` is `None` where zod's is `undefined`.
struct Payload {
    value: Option<Value>,
    issues: Vec<Issue>,
    /// `util.aborted(payload)`: an issue among `issues` that is not a check's `continue: true`
    /// (a type, a value, a missing key, an explicit abort). What a union with no option that
    /// parses reads to choose the one option to answer with (W8 LA-1).
    aborted: bool,
}

impl Payload {
    fn ok(value: Option<Value>) -> Self {
        Self {
            value,
            issues: Vec::new(),
            aborted: false,
        }
    }

    fn with(value: Option<Value>, issue: Issue) -> Self {
        Self {
            value,
            issues: vec![issue],
            aborted: true,
        }
    }
}

fn issue(message: String) -> Issue {
    Issue {
        path: Vec::new(),
        message,
    }
}

/// `invalid_type`: "Invalid input: expected X, received Y".
fn invalid_type(expected: &str, input: Option<&Value>) -> Issue {
    issue(format!(
        "Invalid input: expected {expected}, received {}",
        parsed_type(input)
    ))
}

/// `util.stringifyPrimitive`: a string in double quotes as it is, anything else as `String()`.
fn stringify_primitive(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        Value::Number(_) => js_number(value),
        other => other.to_string(),
    }
}

/// `invalid_value`, for a literal and an enum alike.
fn invalid_value(values: &[Value]) -> Issue {
    issue(if let [one] = values {
        format!("Invalid input: expected {}", stringify_primitive(one))
    } else {
        format!(
            "Invalid option: expected one of {}",
            values
                .iter()
                .map(stringify_primitive)
                .collect::<Vec<_>>()
                .join("|")
        )
    })
}

/// What a length check measures (`_whenHasLength`, `getLengthableOrigin`): a string's code
/// points, an array's items. Nothing for a value with no length; [`Unread`] for any other value
/// with one (an object carrying `length`), which zod measures as `unknown`.
fn measured(input: Option<&Value>) -> Result<Option<(&'static str, &'static str, f64)>, Unread> {
    Ok(match input {
        Some(Value::String(text)) => Some(("string", "characters", text.chars().count() as f64)),
        Some(Value::Array(items)) => Some(("array", "items", items.len() as f64)),
        Some(Value::Object(fields)) if fields.contains_key("length") => return Err(Unread),
        _ => None,
    })
}

fn too_small(origin: &str, unit: &str, minimum: f64) -> Issue {
    issue(format!(
        "Too small: expected {origin} to have >={} {unit}",
        eo_js::number_to_string(minimum)
    ))
}

fn too_big(origin: &str, unit: &str, maximum: f64) -> Issue {
    issue(format!(
        "Too big: expected {origin} to have <={} {unit}",
        eo_js::number_to_string(maximum)
    ))
}

/// `runChecks` for length checks: each runs where the value has a length, unless an issue
/// before it was an explicit abort (only the array's early cap is, and it returns first).
fn run_checks(
    checks: &[Check],
    input: Option<&Value>,
    payload: &mut Payload,
) -> Result<(), Unread> {
    let Some((origin, unit, length)) = measured(input)? else {
        return Ok(());
    };
    for check in checks {
        match *check {
            Check::Min(minimum) if length < minimum => {
                payload.issues.push(too_small(origin, unit, minimum));
            }
            Check::Max(maximum) if length > maximum => {
                payload.issues.push(too_big(origin, unit, maximum));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `inst._zod.run(payload, ctx)`.
fn run(schema: &Node, input: Option<&Value>) -> Result<Payload, Unread> {
    Ok(match schema {
        Node::String(checks) => {
            let Some(Value::String(text)) = input else {
                let mut payload = Payload::with(input.cloned(), invalid_type("string", input));
                run_checks(checks, input, &mut payload)?;
                return Ok(payload);
            };
            // Each check in the schema's order, an overwrite changing what those after it read.
            let mut current = text.clone();
            let mut payload = Payload::ok(None);
            for check in checks {
                let length = current.chars().count() as f64;
                match check {
                    Check::Min(minimum) if length < *minimum => {
                        payload
                            .issues
                            .push(too_small("string", "characters", *minimum));
                    }
                    Check::Max(maximum) if length > *maximum => {
                        payload
                            .issues
                            .push(too_big("string", "characters", *maximum));
                    }
                    Check::Pattern(test, message) if !test(&current) => {
                        payload.issues.push(issue((*message).to_owned()));
                    }
                    Check::Trim => current = crate::ported::js_trim(&current).to_owned(),
                    Check::ToUpperCase => current = current.to_uppercase(),
                    _ => {}
                }
            }
            payload.value = Some(Value::String(current));
            payload
        }
        Node::Boolean => match input {
            Some(Value::Bool(_)) => Payload::ok(input.cloned()),
            _ => Payload::with(input.cloned(), invalid_type("boolean", input)),
        },
        Node::Literal(values) | Node::Enum(values) => match input {
            Some(value) if values.iter().any(|held| js_equal(held, value)) => {
                Payload::ok(input.cloned())
            }
            _ => Payload::with(input.cloned(), invalid_value(values)),
        },
        Node::Array(element, checks) => {
            // `capSize`: an array over a `.max()` is refused before its items are read, and
            // nothing after reads it (the issue is an explicit abort).
            if let Some(Value::Array(items)) = input {
                let over = checks.iter().find_map(|check| match *check {
                    Check::Max(maximum) if items.len() as f64 > maximum => Some(maximum),
                    _ => None,
                });
                if let Some(maximum) = over {
                    return Ok(Payload::with(
                        input.cloned(),
                        too_big("array", "items", maximum),
                    ));
                }
            }
            let mut payload = match input {
                Some(Value::Array(items)) => {
                    let mut issues = Vec::new();
                    let mut aborted = false;
                    let mut out = Vec::with_capacity(items.len());
                    for (index, item) in items.iter().enumerate() {
                        let result = run(element, Some(item))?;
                        aborted |= result.aborted;
                        issues.extend(result.issues.into_iter().map(|mut issue| {
                            issue.path.insert(0, Value::from(index));
                            issue
                        }));
                        // An item zod makes `undefined` is written as `null`; none read here is.
                        out.push(result.value.ok_or(Unread)?);
                    }
                    Payload {
                        value: Some(Value::Array(out)),
                        issues,
                        aborted,
                    }
                }
                _ => Payload::with(input.cloned(), invalid_type("array", input)),
            };
            run_checks(checks, input, &mut payload)?;
            payload
        }
        Node::Object(shape) => match input {
            Some(Value::Object(fields)) => object(shape, fields)?,
            _ => Payload::with(input.cloned(), invalid_type("object", input)),
        },
        Node::Loose(shape) => match input {
            Some(Value::Object(fields)) => {
                let mut payload = object(shape, fields)?;
                if let Some(Value::Object(out)) = &mut payload.value {
                    for (key, value) in fields {
                        if !shape.iter().any(|(known, _)| known == key) {
                            js_object_insert(out, key.clone(), value.clone());
                        }
                    }
                }
                payload
            }
            _ => Payload::with(input.cloned(), invalid_type("object", input)),
        },
        Node::Optional(inner) => match input {
            None if inner.optin() == Some(Rung::Defaulted) => {
                let result = run(inner, None)?;
                Payload::ok(if result.issues.is_empty() {
                    result.value
                } else {
                    None
                })
            }
            None => Payload::ok(None),
            Some(_) => run(inner, input)?,
        },
        Node::Nullable(inner) => match input {
            Some(Value::Null) => Payload::ok(Some(Value::Null)),
            _ => run(inner, input)?,
        },
        Node::Default(inner, default) => match input {
            None => Payload::ok(Some(default.clone())),
            Some(_) => {
                let mut result = run(inner, input)?;
                if result.value.is_none() {
                    result.value = Some(default.clone());
                }
                result
            }
        },
        Node::Number(checks) => match input {
            Some(Value::Number(number)) => {
                let value = number.as_f64().unwrap_or(f64::NAN);
                let mut payload = Payload::ok(input.cloned());
                number_checks(checks, value, &mut payload);
                payload
            }
            _ => Payload::with(input.cloned(), invalid_type("number", input)),
        },
        Node::Record(element) => match input {
            Some(Value::Object(fields)) => {
                let mut out = Map::new();
                let mut issues = Vec::new();
                let mut aborted = false;
                for (key, item) in fields {
                    let result = run(element, Some(item))?;
                    aborted |= result.aborted;
                    issues.extend(result.issues.into_iter().map(|mut issue| {
                        issue.path.insert(0, Value::from(key.as_str()));
                        issue
                    }));
                    if let Some(value) = result.value {
                        js_object_insert(&mut out, key.clone(), value);
                    }
                }
                Payload {
                    value: Some(Value::Object(out)),
                    issues,
                    aborted,
                }
            }
            _ => Payload::with(input.cloned(), invalid_type("record", input)),
        },
        Node::KeyedRecord(checks, element) => match input {
            Some(Value::Object(fields)) => {
                let key_node = Node::String(checks.clone());
                let mut out = Map::new();
                let mut issues = Vec::new();
                let mut aborted = false;
                for (key, item) in fields {
                    let checked = run(&key_node, Some(&Value::from(key.as_str())))?;
                    if !checked.issues.is_empty() {
                        // `invalid_key`, which carries no `continue`.
                        aborted = true;
                        issues.push(Issue {
                            path: vec![Value::from(key.as_str())],
                            message: "Invalid key in record".to_owned(),
                        });
                        continue;
                    }
                    let out_key = match checked.value {
                        Some(Value::String(out_key)) => out_key,
                        _ => key.clone(),
                    };
                    let result = run(element, Some(item))?;
                    aborted |= result.aborted;
                    issues.extend(result.issues.into_iter().map(|mut issue| {
                        issue.path.insert(0, Value::from(key.as_str()));
                        issue
                    }));
                    if let Some(value) = result.value {
                        js_object_insert(&mut out, out_key, value);
                    }
                }
                Payload {
                    value: Some(Value::Object(out)),
                    issues,
                    aborted,
                }
            }
            _ => Payload::with(input.cloned(), invalid_type("record", input)),
        },
        Node::AnyOf(options) => {
            // `handleUnionResults`: the first option that parses; else the one option whose
            // issues are all checks that let parsing continue, where there is exactly one; else
            // `invalid_union`.
            let mut results = Vec::with_capacity(options.len());
            for option in options {
                let result = run(option, input)?;
                if result.issues.is_empty() {
                    return Ok(result);
                }
                results.push(result);
            }
            let mut continuing: Vec<Payload> = results
                .into_iter()
                .filter(|result| !result.aborted)
                .collect();
            if continuing.len() == 1 {
                return Ok(continuing.remove(0));
            }
            Payload::with(input.cloned(), issue("Invalid input".to_owned()))
        }
        Node::Unknown => Payload::ok(input.cloned()),
        Node::Union {
            discriminator,
            options,
        } => match input {
            Some(Value::Object(fields)) => {
                let tag = fields.get(discriminator);
                let chosen = tag.and_then(|tag| {
                    options.iter().find(|option| {
                        option
                            .discriminator_values(discriminator)
                            .is_some_and(|values| values.iter().any(|held| js_equal(held, tag)))
                    })
                });
                match chosen {
                    Some(option) => run(option, input)?,
                    None => {
                        let expected = options
                            .iter()
                            .filter_map(|option| option.discriminator_values(discriminator))
                            .flatten()
                            .map(|value| format!("'{}'", js_string(value)))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        Payload::with(
                            input.cloned(),
                            Issue {
                                path: vec![Value::from(discriminator.as_str())],
                                message: format!(
                                    "Invalid discriminator value. Expected {expected}"
                                ),
                            },
                        )
                    }
                }
            }
            _ => Payload::with(input.cloned(), invalid_type("object", input)),
        },
    })
}

/// `runChecks` for a number's checks: each in order, none after an aborting one (`.int()` on a
/// fraction).
fn number_checks(checks: &[NumberCheck], value: f64, payload: &mut Payload) {
    let shown = eo_js::number_to_string;
    for check in checks {
        match *check {
            NumberCheck::Int => {
                if value.fract() != 0.0 {
                    payload.issues.push(issue(
                        "Invalid input: expected int, received number".to_owned(),
                    ));
                    payload.aborted = true;
                    return;
                }
                if value > MAX_SAFE {
                    payload.issues.push(issue(format!(
                        "Too big: expected int to be <={}",
                        shown(MAX_SAFE)
                    )));
                } else if value < -MAX_SAFE {
                    payload.issues.push(issue(format!(
                        "Too small: expected int to be >={}",
                        shown(-MAX_SAFE)
                    )));
                }
            }
            NumberCheck::Gt(bound) if value <= bound => {
                payload.issues.push(issue(format!(
                    "Too small: expected number to be >{}",
                    shown(bound)
                )));
            }
            NumberCheck::Gte(bound) if value < bound => {
                payload.issues.push(issue(format!(
                    "Too small: expected number to be >={}",
                    shown(bound)
                )));
            }
            _ => {}
        }
    }
}

/// `String(value)` for a literal.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(_) => js_number(value),
        other => other.to_string(),
    }
}

/// `$ZodObject`'s parse: each of the shape's keys in its order (`handlePropertyResult`), the
/// value a new object of the shape's keys.
fn object(shape: &[(String, Node)], input: &Map<String, Value>) -> Result<Payload, Unread> {
    let mut out = Map::new();
    let mut issues = Vec::new();
    let mut aborted = false;
    for (key, child) in shape {
        let present = input.get(key);
        let (optin, optout) = (child.optin(), child.optout());
        let optional_out = optout == Some(Rung::Optional);
        let result = run(child, present)?;
        if present.is_none() && optional_out && optin == Some(Rung::Optional) {
            continue;
        }
        let failed = !result.issues.is_empty();
        if failed {
            if optin.is_some() && optional_out && present.is_none() {
                continue;
            }
            aborted |= result.aborted;
            issues.extend(result.issues.into_iter().map(|mut issue| {
                issue.path.insert(0, Value::from(key.as_str()));
                issue
            }));
        }
        if present.is_none() && optin.is_none() {
            if !failed {
                issues.push(Issue {
                    path: vec![Value::from(key.as_str())],
                    message: "Invalid input: expected nonoptional, received undefined".into(),
                });
                aborted = true;
            }
            continue;
        }
        // An `undefined` value keeps its key in zod, and `JSON.stringify` then leaves it out.
        if let Some(value) = result.value {
            js_object_insert(&mut out, key.clone(), value);
        }
    }
    Ok(Payload {
        value: Some(Value::Object(out)),
        issues,
        aborted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(value: Value) -> Node {
        Node::from_value(&value).expect("a node")
    }

    fn messages(schema: &Node, input: Value) -> Vec<(String, String)> {
        match parse(schema, &input).expect("read here") {
            Ok(value) => vec![("ok".into(), value.to_string())],
            Err(issues) => issues
                .into_iter()
                .map(|issue| {
                    (
                        issue
                            .path
                            .iter()
                            .map(|part| part.to_string())
                            .collect::<Vec<_>>()
                            .join("."),
                        issue.message,
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn strings_are_measured_in_code_points() {
        let min = node(json!({ "k": "string", "checks": [["min", 2]] }));
        let max = node(json!({ "k": "string", "checks": [["max", 1]] }));
        assert_eq!(
            messages(&min, json!("😀")),
            [(
                String::new(),
                "Too small: expected string to have >=2 characters".to_owned()
            )]
        );
        assert_eq!(
            messages(&max, json!("😀")),
            [("ok".into(), "\"😀\"".into())]
        );
        // zod's length checks read an array handed to a string, as zod does.
        assert_eq!(
            messages(&min, json!(["a"])),
            [
                (
                    String::new(),
                    "Invalid input: expected string, received array".to_owned()
                ),
                (
                    String::new(),
                    "Too small: expected array to have >=2 items".to_owned()
                )
            ]
        );
        assert_eq!(parse(&min, &json!({ "length": 0 })), Err(Unread));
    }

    #[test]
    fn an_array_over_its_cap_is_refused_before_its_items() {
        let schema = node(json!({
            "k": "array", "element": { "k": "string", "checks": [["min", 1]] }, "checks": [["min", 3], ["max", 1]],
        }));
        assert_eq!(
            messages(&schema, json!([3, ""])),
            [(
                String::new(),
                "Too big: expected array to have <=1 items".to_owned()
            )]
        );
        assert_eq!(
            messages(&schema, json!([""])),
            [
                (
                    "0".to_owned(),
                    "Too small: expected string to have >=1 characters".to_owned()
                ),
                (
                    String::new(),
                    "Too small: expected array to have >=3 items".to_owned()
                )
            ]
        );
    }

    #[test]
    fn an_object_keeps_its_keys_and_puts_its_defaults_in() {
        let schema = node(json!({ "k": "object", "shape": [
            ["b", { "k": "default", "inner": { "k": "boolean" }, "value": false }],
            ["a", { "k": "default", "inner": { "k": "array", "element": { "k": "string", "checks": [] }, "checks": [] }, "value": [] }],
            ["o", { "k": "optional", "inner": { "k": "string", "checks": [] } }],
            ["n", { "k": "nullable", "inner": { "k": "string", "checks": [["min", 1]] } }],
        ] }));
        assert_eq!(
            messages(&schema, json!({ "z": 1, "n": null })),
            [("ok".into(), r#"{"b":false,"a":[],"n":null}"#.into())]
        );
        assert_eq!(
            messages(&schema, json!({ "a": null, "o": 1 })),
            [
                (
                    "\"a\"".to_owned(),
                    "Invalid input: expected array, received null".to_owned()
                ),
                (
                    "\"o\"".to_owned(),
                    "Invalid input: expected string, received number".to_owned()
                ),
                (
                    "\"n\"".to_owned(),
                    "Invalid input: expected string, received undefined".to_owned()
                )
            ]
        );
    }

    #[test]
    fn a_discriminated_union_picks_its_option_by_the_tag() {
        let schema = node(json!({ "k": "union", "discriminator": "v", "options": [
            { "k": "object", "shape": [["v", { "k": "literal", "values": ["a"] }], ["x", { "k": "string", "checks": [] }]] },
            { "k": "object", "shape": [["v", { "k": "literal", "values": ["b"] }]] },
        ] }));
        assert_eq!(
            messages(&schema, json!({ "v": 3 })),
            [(
                "\"v\"".to_owned(),
                "Invalid discriminator value. Expected 'a' | 'b'".to_owned()
            )]
        );
        assert_eq!(
            messages(&schema, json!({ "v": "a" })),
            [(
                "\"x\"".to_owned(),
                "Invalid input: expected string, received undefined".to_owned()
            )]
        );
        assert_eq!(
            messages(&schema, json!(null)),
            [(
                String::new(),
                "Invalid input: expected object, received null".to_owned()
            )]
        );
        let enumerated = node(json!({ "k": "enum", "values": ["met", "not_met"] }));
        assert_eq!(
            messages(&enumerated, json!("x")),
            [(
                String::new(),
                "Invalid option: expected one of \"met\"|\"not_met\"".to_owned()
            )]
        );
        let literal = node(json!({ "k": "literal", "values": [true] }));
        assert_eq!(
            messages(&literal, json!(false)),
            [(String::new(), "Invalid input: expected true".to_owned())]
        );
    }

    #[test]
    fn a_node_outside_what_is_read_here_is_refused() {
        assert!(Node::from_value(&json!({ "k": "pipe" })).is_err());
        assert!(
            Node::from_value(
                &json!({ "k": "object", "shape": [["toString", { "k": "boolean" }]] })
            )
            .is_err()
        );
    }
}
