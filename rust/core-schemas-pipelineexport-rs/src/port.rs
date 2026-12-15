//! The Rust port of `packages/core/src/schemas/pipelineExport.ts`: the boards of a pipeline
//! document, and the role in one that asks for the admin grant.
//!
//! The schemas stay in TypeScript; these are the functions the file exports. The values are
//! read with JS semantics (`eo_js`), so a document the types never promised answers as the
//! original answers it. `stepIds` is any iterable, a `Set` (its `$set` marker) included.

#![forbid(unsafe_code)]

/// `namesAdminServer`, as `rust/core-agent-capabilities-rs` ports it.
#[path = "../../core-agent-capabilities-rs/src/port.rs"]
pub mod capabilities;

use eo_js::{Js, Kind};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// A `Set` key under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
/// (Copied from `rust/archive-rs`.)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(Vec<u16>),
    Ref(usize),
}

fn key(value: &Js<'_>) -> Key {
    match value.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) => Key::Num(if n.is_nan() { f64::NAN } else { n + 0.0 }.to_bits()),
        Kind::String(units) => Key::Str(units),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(value.json().map_or(0, |v| std::ptr::from_ref(v).addr()))
        }
    }
}

/// A `Set`/`Map` marker's elements (a Map's as `[key, value]` pairs).
/// (Copied from `rust/core-itemtypeauthoring-rs`.)
fn collection<'v>(value: &Js<'v>) -> Option<&'v [Value]> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let (tag, items) = o.iter().next()?;
    (tag == "$set" || tag == "$map").then_some(items.as_array()?.as_slice())
}

/// `for (const each of value)`: arrays, a `Set`'s elements, a `Map`'s pairs, a string's code
/// points; `Err(())` where the value is not iterable.
fn iterate<'v>(value: &Js<'v>) -> Result<Vec<Js<'v>>, ()> {
    if let Some(items) = collection(value) {
        return Ok(items.iter().map(Js::of).collect());
    }
    match (value.input_json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(a.iter().map(Js::of).collect()),
        (_, Kind::String(u)) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                Js::owned(c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                ))
            })
            .collect()),
        _ => Err(()),
    }
}

/// Port of `documentBoards` (`packages/core/src/schemas/pipelineExport.ts:956`).
fn boards_of(document: &Js<'_>) -> Result<Vec<Value>, String> {
    let mut boards = vec![json!({
        "key": null,
        "pipeline": document.get("pipeline")?.to_value(),
        "steps": document.get("steps")?.to_value(),
        "routes": document.get("routes")?.to_value(),
    })];
    let rest = document.get("boards")?;
    let rest = iterate(&rest).map_err(|()| "TypeError: document.boards is not iterable")?;
    boards.extend(rest.iter().map(Js::to_value));
    Ok(boards)
}

/// Port of `documentBoards` (`packages/core/src/schemas/pipelineExport.ts:956`).
pub fn document_boards(document: Value) -> Result<Vec<Value>, String> {
    boards_of(&Js::of(&document))
}

/// Port of `documentSteps` (`packages/core/src/schemas/pipelineExport.ts:961`).
pub fn document_steps(document: Value) -> Result<Value, String> {
    let mut steps = Vec::new();
    for board in boards_of(&Js::of(&document))? {
        let board = Js::of(&board);
        let held = board.get("steps")?;
        match held.input_json() {
            Some(Value::Array(a)) => steps.extend(a.iter().cloned()),
            _ => steps.push(held.to_value()),
        }
    }
    Ok(Value::Array(steps))
}

/// `new Set(stepIds)`, as the keys it holds.
fn set_of(step_ids: &Js<'_>) -> Result<HashSet<Key>, String> {
    if step_ids.is_nullish() {
        return Ok(HashSet::new());
    }
    let items = iterate(step_ids).map_err(|()| {
        let what = match step_ids.kind() {
            Kind::Bool(_) => format!("boolean {}", step_ids.to_js_string()),
            Kind::Number(_) => format!("number {}", step_ids.to_js_string()),
            _ => "object".into(),
        };
        format!("TypeError: {what} is not iterable (cannot read property Symbol(Symbol.iterator))")
    })?;
    Ok(items.iter().map(key).collect())
}

fn holding(document: &Js<'_>, step_ids: &Js<'_>) -> Result<Option<usize>, String> {
    let boards = boards_of(document)?;
    if boards.len() == 1 {
        return Ok(Some(0));
    }
    let wanted = set_of(step_ids)?;
    let mut best = None;
    let mut most = 0;
    for (index, board) in boards.iter().enumerate() {
        let board = Js::of(board);
        let steps = board.get("steps")?;
        let held = steps
            .filter("board.steps", |step| {
                Ok(wanted.contains(&key(&step.get("id")?)))
            })?
            .len();
        if held > most {
            best = Some(index);
            most = held;
        }
    }
    Ok(best)
}

/// A board index as the number the original answers.
fn index_value(index: Option<usize>) -> Option<f64> {
    index.and_then(|i| u32::try_from(i).ok()).map(f64::from)
}

/// Port of `boardHolding` (`packages/core/src/schemas/pipelineExport.ts:977`).
pub fn board_holding(document: Value, step_ids: Value) -> Result<Option<f64>, String> {
    Ok(index_value(holding(
        &Js::of(&document),
        &Js::of(&step_ids),
    )?))
}

fn with_key(document: &Js<'_>, key: &Js<'_>) -> Result<Option<usize>, String> {
    for (index, board) in boards_of(document)?.iter().enumerate() {
        if Js::of(board).get("key")?.strict_eq(key) {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Port of `boardWithKey` (`packages/core/src/schemas/pipelineExport.ts:994`).
pub fn board_with_key(document: Value, key: Value) -> Result<Option<f64>, String> {
    Ok(index_value(with_key(&Js::of(&document), &Js::of(&key))?))
}

/// Port of `sameBoard` (`packages/core/src/schemas/pipelineExport.ts:1009`).
pub fn same_board(base: Value, step_ids: Value, next: Value) -> Result<Option<f64>, String> {
    let base = Js::of(&base);
    let Some(index) = holding(&base, &Js::of(&step_ids))? else {
        return Ok(None);
    };
    let boards = boards_of(&base)?;
    let board = Js::opt(boards.get(index));
    let key = board.get("key")?;
    Ok(index_value(with_key(&Js::of(&next), &key)?))
}

/// `array[index]` for a number index: only a whole number in range names an element.
fn element(items: &[Value], index: f64) -> Option<&Value> {
    if index.fract() != 0.0 || !(0.0..4_294_967_295.0).contains(&index) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number in 0..2^32-1"
    )]
    items.get(index as usize)
}

/// `{ ...value }`: own enumerable properties, an array's by index. (After `rust/watch-rs`.)
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// Port of `boardDocument` (`packages/core/src/schemas/pipelineExport.ts:1024`).
pub fn board_document(document: Value, index: f64) -> Result<Value, String> {
    let document = Js::of(&document);
    let boards = boards_of(&document)?;
    let found = Js::opt(element(&boards, index));
    let board = if found.is_nullish() {
        let first = boards_of(&document)?;
        Js::owned(first.into_iter().next().unwrap_or(Value::Null))
    } else {
        found
    };
    let mut out = spread(&document);
    for name in ["pipeline", "steps", "routes"] {
        out.insert(name.into(), board.get(name)?.to_value());
    }
    out.insert("boards".into(), json!([]));
    Ok(Value::Object(out))
}

/// `namesAdminServer(allowed)`, reading each entry as JS would.
fn names_admin_server(allowed: &Js<'_>) -> Result<bool, String> {
    allowed.some("allowed", |tool| {
        if tool.is_str(ADMIN_MCP_SERVER_NAME) {
            return Ok(true);
        }
        match tool.as_string() {
            Some(name) => capabilities::names_admin_server(vec![name]),
            None if tool.is_nullish() => Err(format!(
                "TypeError: Cannot read properties of {} (reading 'startsWith')",
                if tool.is_null() { "null" } else { "undefined" }
            )),
            None => Err("TypeError: tool.startsWith is not a function".into()),
        }
    })
}

/// Port of `roleAskingForAdminGrant` (`packages/core/src/schemas/pipelineExport.ts:1040`).
pub fn role_asking_for_admin_grant(document: Value) -> Result<Value, String> {
    let document = Js::of(&document);
    let roles = document.get("roles")?;
    let found = roles.find("document.roles", |role| {
        let allowed = role.get("allowedTools")?;
        Ok(!allowed.is_null() && names_admin_server(&allowed)?)
    })?;
    let Some(found) = found else {
        return Ok(Value::Null);
    };
    let found = Js::of(found);
    let slug = found.get("slug")?;
    Ok(if slug.is_nullish() {
        Value::Null
    } else {
        slug.to_value()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Value {
        json!({
            "pipeline": { "name": "a" },
            "steps": [{ "id": "s1" }],
            "routes": [],
            "boards": [
                { "key": "b", "pipeline": { "name": "b" }, "steps": [{ "id": "s2" }, { "id": "s3" }], "routes": [] }
            ],
            "roles": [{ "slug": "r", "allowedTools": ["Read", "mcp__eo_admin__x"] }]
        })
    }

    #[test]
    fn boards_and_steps() {
        assert_eq!(document_boards(doc()).unwrap().len(), 2);
        assert_eq!(
            document_steps(doc()).unwrap(),
            json!([{ "id": "s1" }, { "id": "s2" }, { "id": "s3" }])
        );
        assert!(document_boards(json!({})).is_err());
        assert!(document_boards(Value::Null).is_err());
    }

    #[test]
    fn which_board() {
        assert_eq!(
            board_holding(doc(), json!({ "$set": ["s3"] })).unwrap(),
            Some(1.0)
        );
        assert_eq!(board_holding(doc(), json!(["zz"])).unwrap(), None);
        assert!(board_holding(doc(), json!(5)).is_err());
        assert_eq!(board_with_key(doc(), Value::Null).unwrap(), Some(0.0));
        assert_eq!(board_with_key(doc(), json!("b")).unwrap(), Some(1.0));
        assert_eq!(same_board(doc(), json!(["s2"]), doc()).unwrap(), Some(1.0));
        let one = board_document(doc(), 1.0).unwrap();
        assert_eq!(one["pipeline"], json!({ "name": "b" }));
        assert_eq!(one["boards"], json!([]));
        assert_eq!(
            board_document(doc(), 7.5).unwrap()["pipeline"],
            json!({ "name": "a" })
        );
    }

    #[test]
    fn admin_grant() {
        assert_eq!(role_asking_for_admin_grant(doc()).unwrap(), json!("r"));
        assert_eq!(
            role_asking_for_admin_grant(
                json!({ "roles": [{ "slug": "x", "allowedTools": null }] })
            )
            .unwrap(),
            Value::Null
        );
        assert!(
            role_asking_for_admin_grant(json!({ "roles": [{ "allowedTools": [5] }] })).is_err()
        );
        assert!(role_asking_for_admin_grant(json!({ "roles": [{}] })).is_err());
    }
}
