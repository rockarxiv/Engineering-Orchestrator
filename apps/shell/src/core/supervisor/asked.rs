//! What the supervisor's helpers (part 1) lean on to read the entities they are handed and the
//! answers they are given: a field that may be missing, `undefined` as eo-js writes it, a JS
//! `Map` or `Set` built in insertion order as rust/RULES.md's markers carry one, and the
//! comparisons JavaScript makes. Built on `core::memory::js` rather than beside it.

use std::cmp::Ordering;

use eo_js::Js;
use serde_json::{Map, Value, json};

use crate::core::memory::js::{get, js_number};
use crate::core::unported::is_undefined;

/// `value[key]` as a value, `undefined` (eo-js's marker) where it is missing.
pub fn field(value: &Value, key: &str) -> Value {
    get(value, key)
        .cloned()
        .unwrap_or_else(eo_js::undefined_value)
}

/// An answer that may be `undefined` or `null`: `None` for either.
pub fn found(answer: Value) -> Option<Value> {
    (!answer.is_null() && !is_undefined(&answer)).then_some(answer)
}

/// `Number(value[key])`, `NaN` where it is missing.
pub fn num(value: &Value, key: &str) -> f64 {
    get(value, key).map_or(f64::NAN, |found| Js::of(found).to_number())
}

/// `value[key] ?? 0` as a number.
pub fn num_or_zero(value: &Value, key: &str) -> f64 {
    match get(value, key) {
        None | Some(Value::Null) => 0.0,
        Some(found) => Js::of(found).to_number(),
    }
}

/// JavaScript's `a < b`.
pub fn lt(a: &Value, b: &Value) -> bool {
    eo_js::lt(&Js::of(a), &Js::of(b))
}

/// `a === b` on two values that are there (an `undefined` marker included).
pub fn same(a: &Value, b: &Value) -> bool {
    Js::of(a).strict_eq(&Js::of(b))
}

/// `a.localeCompare(b)` on ids: UUIDs and step ids are lowercase ASCII, where ICU's order is the
/// code units' (digits, then letters, the dashes in the same places).
pub fn compare_ids(a: &Value, b: &Value) -> f64 {
    let (a, b) = (Js::of(a).to_js_string(), Js::of(b).to_js_string());
    match crate::ported::js::utf16_cmp(&a, &b) {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    }
}

/// A JS `Map`, in insertion order, its keys compared as `SameValueZero` compares strings and
/// numbers.
#[derive(Default, Clone, Debug)]
pub struct JsMap {
    entries: Vec<(Value, Value)>,
}

impl JsMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// The entries of a `{"$map": [[k, v]..]}` marker.
    pub fn of(marker: &Value) -> Self {
        let mut map = Self::new();
        for pair in crate::core::memory::js::marker_entries(Some(marker), "$map") {
            if let Some([key, value]) = pair.as_array().map(Vec::as_slice) {
                map.set(key.clone(), value.clone());
            }
        }
        map
    }

    /// `map.set(key, value)`: a key already there keeps its place.
    pub fn set(&mut self, key: Value, value: Value) {
        match self.entries.iter_mut().find(|(held, _)| same(held, &key)) {
            Some(entry) => entry.1 = value,
            None => self.entries.push((key, value)),
        }
    }

    pub fn get(&self, key: &Value) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(held, _)| same(held, key))
            .map(|(_, value)| value)
    }

    pub fn has(&self, key: &Value) -> bool {
        self.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(Value, Value)> {
        self.entries.iter()
    }

    /// The marker JSON carries it as.
    pub fn to_json(&self) -> Value {
        json!({ "$map": self.entries.iter().map(|(key, value)| json!([key, value])).collect::<Vec<_>>() })
    }
}

/// A JS `Set`, in insertion order.
#[derive(Default, Clone, Debug)]
pub struct JsSet {
    values: Vec<Value>,
}

impl JsSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// The members of a `{"$set": [..]}` marker, or of an array.
    pub fn of(marker: &Value) -> Self {
        let members = match marker {
            Value::Array(members) => members.as_slice(),
            other => crate::core::memory::js::marker_entries(Some(other), "$set"),
        };
        members.iter().cloned().collect()
    }

    /// `set.add(value)`.
    pub fn add(&mut self, value: Value) {
        if !self.has(&value) {
            self.values.push(value);
        }
    }

    pub fn has(&self, value: &Value) -> bool {
        self.values.iter().any(|held| same(held, value))
    }

    /// `set.delete(value)`.
    pub fn delete(&mut self, value: &Value) {
        self.values.retain(|held| !same(held, value));
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.values.iter()
    }

    /// The marker JSON carries it as.
    pub fn to_json(&self) -> Value {
        json!({ "$set": self.values })
    }
}

impl FromIterator<Value> for JsSet {
    fn from_iter<I: IntoIterator<Item = Value>>(iter: I) -> Self {
        let mut set = JsSet::new();
        for value in iter {
            set.add(value);
        }
        set
    }
}

/// An object literal, `undefined` fields left out as `JSON.stringify` leaves them.
pub fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut out = Map::new();
    for (key, value) in fields {
        if !is_undefined(&value) {
            out.insert(key.to_owned(), value);
        }
    }
    Value::Object(out)
}

/// `{ ...base, key: value }`: `base`'s fields, then `key` (in its place if `base` had it).
pub fn spread(base: &Value, more: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    for (key, value) in more {
        if is_undefined(&value) {
            out.remove(key);
        } else {
            out.insert(key.to_owned(), value);
        }
    }
    Value::Object(out)
}

/// A count as JSON writes it.
pub fn count(n: usize) -> Value {
    #[expect(clippy::cast_precision_loss, reason = "a count of rows")]
    js_number(n as f64)
}
