//! The record's request schemas (`packages/core/src/ipc.ts`, `record.ts`) as data, and zod's
//! parse of a payload against one: unknown keys dropped, `.default(...)` filled in where a key is
//! absent, and each refusal in zod's own words, in the order zod meets them.
//!
//! A command of `record:apply` is a union of fifteen objects, some thirty keys deep in defaults,
//! so the shapes are written once here as the contract writes them, where `channels::checks`
//! writes a function per channel.

use serde_json::{Map, Value};

use crate::ported::{expected, received};

/// The least a number may be.
#[derive(Clone, Copy)]
pub enum Least {
    Any,
    /// `.nonnegative()`.
    Zero,
    /// `.positive()`.
    AboveZero,
}

pub enum Shape {
    /// `z.string()`.
    Text,
    /// `z.string().min(1)`.
    Filled,
    /// `z.number()`, with `.nonnegative()` or `.positive()`.
    Number(Least),
    /// `z.number().int()`, with its floor and `.max(n)`.
    Int(Least, Option<i64>),
    /// `z.boolean()`.
    Flag,
    /// `z.unknown()`.
    Unknown,
    /// `z.unknown()` as a key of an object: anything, so long as the key is there.
    Present,
    /// `z.literal("…")`.
    Literal(&'static str),
    /// `z.enum([…])`.
    OneOf(&'static [&'static str]),
    /// `.nullable()`.
    Nullable(Box<Shape>),
    /// `.optional()`.
    Optional(Box<Shape>),
    /// `.default(…)`: what an absent key is given, unparsed, as zod gives it.
    Or(Box<Shape>, fn() -> Value),
    /// `z.array(…)`, with `.max(n)`.
    List(Box<Shape>, Option<usize>),
    /// `z.object({ … })`.
    Object(Vec<(&'static str, Shape)>),
    /// `z.discriminatedUnion(key, [ … ])`: each member by its literal.
    Kinds(&'static str, Vec<(&'static str, Shape)>),
    /// `z.intersection(a, b)` of two objects.
    Both(Box<Shape>, Box<Shape>),
    /// `z.preprocess(f, …)` and the schemas written elsewhere: the value as parsed; `None` with
    /// its issues pushed, or with none for a key the parse leaves out.
    Custom(fn(Option<&Value>, &mut Vec<String>) -> Option<Value>),
}

pub fn nullable(shape: Shape) -> Shape {
    Shape::Nullable(Box::new(shape))
}

pub fn optional(shape: Shape) -> Shape {
    Shape::Optional(Box::new(shape))
}

pub fn or(shape: Shape, default: fn() -> Value) -> Shape {
    Shape::Or(Box::new(shape), default)
}

/// `.nullable().default(null)`.
pub fn or_null(shape: Shape) -> Shape {
    or(nullable(shape), || Value::Null)
}

pub fn list(shape: Shape) -> Shape {
    Shape::List(Box::new(shape), None)
}

const SAFE: f64 = 9_007_199_254_740_991.0;

fn number(value: &Value, least: Least, whole: bool, most: Option<i64>, issues: &mut Vec<String>) {
    let Some(given) = value.as_f64() else {
        return;
    };
    if whole {
        if given.fract() != 0.0 {
            issues.push("Invalid input: expected int, received number".into());
        } else if given > SAFE {
            issues.push("Too big: expected int to be <=9007199254740991".into());
        } else if given < -SAFE {
            issues.push("Too small: expected int to be >=-9007199254740991".into());
        }
    }
    match least {
        Least::Zero if given < 0.0 => issues.push("Too small: expected number to be >=0".into()),
        Least::AboveZero if given <= 0.0 => {
            issues.push("Too small: expected number to be >0".into());
        }
        _ => {}
    }
    if let Some(most) = most
        && given > most as f64
    {
        issues.push(format!("Too big: expected number to be <={most}"));
    }
}

/// The value as the schema parses it: `Some(None)` for a key the parse leaves out, `None` where
/// it refused (its issues pushed).
pub fn parse(
    shape: &Shape,
    value: Option<&Value>,
    issues: &mut Vec<String>,
) -> Option<Option<Value>> {
    let before = issues.len();
    let parsed = match shape {
        Shape::Text | Shape::Filled => match value {
            Some(Value::String(text)) => {
                if matches!(shape, Shape::Filled) && text.is_empty() {
                    issues.push("Too small: expected string to have >=1 characters".into());
                }
                value.cloned()
            }
            other => {
                issues.push(expected("string", other));
                None
            }
        },
        Shape::Number(least) => match value {
            Some(given @ Value::Number(_)) => {
                number(given, *least, false, None, issues);
                value.cloned()
            }
            other => {
                issues.push(expected("number", other));
                None
            }
        },
        Shape::Int(least, most) => match value {
            Some(given @ Value::Number(_)) => {
                number(given, *least, true, *most, issues);
                value.cloned()
            }
            other => {
                issues.push(expected("number", other));
                None
            }
        },
        Shape::Flag => match value {
            Some(Value::Bool(_)) => value.cloned(),
            other => {
                issues.push(expected("boolean", other));
                None
            }
        },
        Shape::Unknown => return Some(value.cloned()),
        Shape::Present => match value {
            Some(given) => Some(given.clone()),
            None => {
                issues.push("Invalid input: expected nonoptional, received undefined".into());
                None
            }
        },
        Shape::Literal(wanted) => match value {
            Some(Value::String(text)) if text == wanted => value.cloned(),
            _ => {
                issues.push(format!("Invalid input: expected \"{wanted}\""));
                None
            }
        },
        Shape::OneOf(options) => match value {
            Some(Value::String(text)) if options.contains(&text.as_str()) => value.cloned(),
            _ => {
                issues.push(format!(
                    "Invalid option: expected one of {}",
                    options
                        .iter()
                        .map(|option| format!("\"{option}\""))
                        .collect::<Vec<_>>()
                        .join("|")
                ));
                None
            }
        },
        Shape::Nullable(inner) => match value {
            Some(Value::Null) => Some(Value::Null),
            other => return parse(inner, other, issues),
        },
        Shape::Optional(inner) => match value {
            None => return Some(None),
            other => return parse(inner, other, issues),
        },
        Shape::Or(inner, default) => match value {
            None => Some(default()),
            other => return parse(inner, other, issues),
        },
        Shape::List(inner, most) => match value {
            Some(Value::Array(items)) => {
                let mut parsed = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(item) = parse(inner, Some(item), issues) {
                        parsed.push(item.unwrap_or(Value::Null));
                    }
                }
                if let Some(most) = most
                    && items.len() > *most
                {
                    issues.push(format!("Too big: expected array to have <={most} items"));
                }
                Some(Value::Array(parsed))
            }
            other => {
                issues.push(expected("array", other));
                None
            }
        },
        Shape::Object(keys) => match value {
            Some(Value::Object(fields)) => Some(Value::Object(object(keys, fields, issues))),
            other => {
                issues.push(expected("object", other));
                None
            }
        },
        Shape::Kinds(key, members) => match value {
            Some(Value::Object(fields)) => {
                let named = fields.get(*key).and_then(Value::as_str);
                match members.iter().find(|(kind, _)| Some(*kind) == named) {
                    Some((_, member)) => return parse(member, value, issues),
                    None => {
                        let kinds: Vec<String> = members
                            .iter()
                            .map(|(kind, _)| format!("'{kind}'"))
                            .collect();
                        issues.push(format!(
                            "Invalid discriminator value. Expected {}",
                            kinds.join(" | ")
                        ));
                        None
                    }
                }
            }
            other => {
                issues.push(expected("object", other));
                None
            }
        },
        Shape::Both(left, right) => {
            let left = parse(left, value, issues);
            let right = parse(right, value, issues);
            match (left, right) {
                (Some(Some(Value::Object(mut merged))), Some(Some(Value::Object(more)))) => {
                    merged.extend(more);
                    Some(Value::Object(merged))
                }
                _ => None,
            }
        }
        Shape::Custom(check) => match check(value, issues) {
            // Nothing parsed and nothing refused: a key the schema leaves out.
            None if issues.len() == before => return Some(None),
            parsed => parsed,
        },
    };
    if issues.len() > before {
        return None;
    }
    parsed.map(Some)
}

fn object(
    keys: &[(&'static str, Shape)],
    fields: &Map<String, Value>,
    issues: &mut Vec<String>,
) -> Map<String, Value> {
    let mut parsed = Map::new();
    for (key, shape) in keys {
        if let Some(Some(value)) = parse(shape, fields.get(*key), issues) {
            parsed.insert((*key).to_owned(), value);
        }
    }
    parsed
}

/// A payload against its channel's request schema: what the handler receives, or zod's issues.
pub fn checked(shape: &Shape, payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut issues = Vec::new();
    match parse(shape, payload, &mut issues) {
        Some(Some(value)) if issues.is_empty() => Ok(value),
        _ if issues.is_empty() => Err(vec![format!(
            "Invalid input: expected object, received {}",
            received(payload)
        )]),
        _ => Err(issues),
    }
}
