//! What the native engine needs of JavaScript on top of `eo_js`: `Map` and `Set` as the
//! recordings and the other ports carry them (`{"$map": [[k, v], ..]}`, `{"$set": [..]}`),
//! keys compared as `SameValueZero` compares them, numbers that may be `NaN` or infinite, and
//! `String.prototype.localeCompare`.

use eo_js::{Js, Kind};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// A failure the TypeScript would have thrown, worded as it would have worded it.
pub type JsResult<T> = Result<T, String>;

/// A JS value as a `Map` or `Set` key: `SameValueZero` for primitives (`-0` is `0`, `NaN` is
/// `NaN`), and an object by its contents, which is what a recorded object is anyway.
pub(crate) fn key(value: &Js<'_>) -> String {
    if let Some(Value::String(s)) = value.json() {
        return format!("s{s}");
    }
    match value.kind() {
        Kind::Undefined => "u".into(),
        Kind::Null => "l".into(),
        Kind::Bool(b) => if b { "t" } else { "f" }.into(),
        Kind::Number(0.0) => "n0".into(),
        Kind::Number(n) => format!("n{}", eo_js::number_to_string(n)),
        Kind::String(units) => format!("s{}", String::from_utf16_lossy(&units)),
        Kind::Array(_) | Kind::Object(_) => format!("o{}", value.to_value()),
    }
}

/// The key of a plain string.
pub(crate) fn str_key(s: &str) -> String {
    format!("s{s}")
}

/// `value[name]`'s key.
pub(crate) fn field_key(value: &Value, name: &str) -> JsResult<String> {
    Ok(key(&Js::of(value).get(name)?))
}

/// `value[name]`, as JSON (`undefined` as its marker).
pub(crate) fn field(value: &Value, name: &str) -> JsResult<Value> {
    Ok(Js::of(value).get(name)?.to_value())
}

/// `value[name]` read as a template literal would print it.
pub(crate) fn text(value: &Value, name: &str) -> JsResult<String> {
    Ok(Js::of(value).get(name)?.to_js_string())
}

/// Whether `value[name]` is truthy.
pub(crate) fn truthy(value: &Value, name: &str) -> JsResult<bool> {
    Ok(Js::of(value).get(name)?.truthy())
}

/// `value[name] === literal`.
pub(crate) fn is(value: &Value, name: &str, literal: &str) -> JsResult<bool> {
    Ok(Js::of(value).get(name)?.is_str(literal))
}

/// `value[name] === null`.
pub(crate) fn is_null(value: &Value, name: &str) -> JsResult<bool> {
    Ok(Js::of(value).get(name)?.is_null())
}

/// An object literal built of `(key, value)` pairs, leaving out a value that is `undefined`,
/// as the TypeScript's object is written out.
pub(crate) fn object<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut out = Map::new();
    for (name, value) in pairs {
        if !Js::of(&value).is_undefined() {
            out.insert(name.to_owned(), value);
        }
    }
    Value::Object(out)
}

/// `{ ...target, ...source }` for an object source: its own entries, later keys winning in
/// the place the first one took. A primitive spreads nothing.
pub(crate) fn spread_into(target: &mut Value, source: &Value) {
    let (Value::Object(target), Value::Object(source)) = (target, source) else {
        return;
    };
    for (name, value) in source {
        if Js::of(value).is_undefined() {
            continue;
        }
        target.insert(name.clone(), value.clone());
    }
}

/// `map.get(key)` on a `Map` as JSON carries it (`{"$map": [[k, v], ..]}`, or a plain
/// object's own keys); `map?.get(key)` where the map is nullish finds nothing.
pub(crate) fn map_get<'v>(map: &'v Value, wanted: &Js<'_>) -> Option<&'v Value> {
    let wanted = key(wanted);
    match map {
        Value::Object(o) if o.len() == 1 && o.contains_key("$map") => o
            .get("$map")
            .and_then(Value::as_array)?
            .iter()
            .rev()
            .find_map(|entry| match entry.as_array().map(Vec::as_slice) {
                Some([k, v]) if key(&Js::of(k)) == wanted => Some(v),
                _ => None,
            }),
        Value::Object(o) if !is_marker(o) => wanted.strip_prefix('s').and_then(|name| o.get(name)),
        _ => None,
    }
}

/// `map.has(key)`.
pub(crate) fn map_has(map: &Value, wanted: &Js<'_>) -> bool {
    map_get(map, wanted).is_some()
}

/// `[...map.entries()]`, a key set later keeping the place it was first set at.
pub(crate) fn map_pairs(map: &Value) -> Vec<(Value, Value)> {
    let mut out: JsMap<Value> = JsMap::new();
    if let Ok(entries) = map_entries(map) {
        for (k, v) in entries {
            out.set(k, v);
        }
    }
    out.entries
}

fn is_marker(o: &Map<String, Value>) -> bool {
    o.len() == 1
        && o.keys()
            .all(|k| matches!(k.as_str(), "$undefined" | "$num" | "$utf16" | "$set"))
}

/// `list.join(separator)`: nullish elements as nothing, the rest as `String` prints them.
pub(crate) fn join(list: &[Value], separator: &str) -> String {
    list.iter()
        .map(|each| {
            let each = Js::of(each);
            if each.is_nullish() {
                String::new()
            } else {
                each.to_js_string()
            }
        })
        .collect::<Vec<_>>()
        .join(separator)
}

/// A value read from the input, or none where it is `undefined`.
pub(crate) fn defined(value: Value) -> Option<Value> {
    if Js::of(&value).is_undefined() {
        None
    } else {
        Some(value)
    }
}

/// A JS `Map`, in insertion order, looked up by `SameValueZero`.
///
/// Read from `{"$map": [[k, v], ..]}` (how the recordings and the other ports carry one), from
/// an array of pairs, or from a plain object (its own keys, as `new Map(Object.entries(o))`).
#[derive(Clone, Debug)]
pub struct JsMap<V> {
    entries: Vec<(Value, V)>,
    index: HashMap<String, usize>,
}

impl<V> Default for JsMap<V> {
    fn default() -> Self {
        JsMap {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<V> JsMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// `map.set(key, value)`: a key already there keeps its place.
    pub fn set(&mut self, key_value: Value, value: V) {
        let k = key(&Js::of(&key_value));
        match self.index.get(&k) {
            Some(&at) => self.entries[at].1 = value,
            None => {
                self.index.insert(k, self.entries.len());
                self.entries.push((key_value, value));
            }
        }
    }

    pub fn get(&self, key_value: &Js<'_>) -> Option<&V> {
        self.get_key(&key(key_value))
    }

    pub fn get_str(&self, key_str: &str) -> Option<&V> {
        self.get_key(&str_key(key_str))
    }

    pub(crate) fn get_key(&self, k: &str) -> Option<&V> {
        self.index.get(k).map(|&at| &self.entries[at].1)
    }

    pub fn has(&self, key_value: &Js<'_>) -> bool {
        self.index.contains_key(&key(key_value))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Value, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.entries.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, v)| v)
    }
}

/// The entries of a `Map` as JSON carries it.
pub(crate) fn map_entries(value: &Value) -> Result<Vec<(Value, Value)>, String> {
    match value {
        Value::Object(o) if o.len() == 1 && o.contains_key("$map") => {
            let Some(Value::Array(pairs)) = o.get("$map") else {
                return Err("a $map marker holds an array of pairs".into());
            };
            pairs.iter().map(pair).collect()
        }
        Value::Array(pairs) => pairs.iter().map(pair).collect(),
        Value::Object(o) => Ok(o
            .iter()
            .map(|(k, v)| (Value::String(k.clone()), v.clone()))
            .collect()),
        other => Err(format!("expected a Map, found {other}")),
    }
}

fn pair(entry: &Value) -> Result<(Value, Value), String> {
    match entry.as_array().map(Vec::as_slice) {
        Some([k, v]) => Ok((k.clone(), v.clone())),
        _ => Err(format!("a Map entry is a [key, value] pair, not {entry}")),
    }
}

impl<'de, V: DeserializeOwned> Deserialize<'de> for JsMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let mut map = JsMap::new();
        for (k, v) in map_entries(&value).map_err(D::Error::custom)? {
            map.set(k, serde_json::from_value(v).map_err(D::Error::custom)?);
        }
        Ok(map)
    }
}

/// A JS `Set`, in insertion order, asked by `SameValueZero`.
///
/// Read from `{"$set": [..]}` or from an array.
#[derive(Clone, Debug, Default)]
pub struct JsSet {
    values: Vec<Value>,
    index: HashSet<String>,
}

impl JsSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// `set.add(value)`.
    pub fn add(&mut self, value: Value) {
        if self.index.insert(key(&Js::of(&value))) {
            self.values.push(value);
        }
    }

    pub fn has(&self, value: &Js<'_>) -> bool {
        self.index.contains(&key(value))
    }

    pub fn has_str(&self, value: &str) -> bool {
        self.index.contains(&str_key(value))
    }

    pub(crate) fn has_key(&self, k: &str) -> bool {
        self.index.contains(k)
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

impl<'de> Deserialize<'de> for JsSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let values = match value {
            Value::Object(mut o) if o.len() == 1 && o.contains_key("$set") => {
                match o.remove("$set") {
                    Some(Value::Array(values)) => values,
                    _ => return Err(D::Error::custom("a $set marker holds an array")),
                }
            }
            Value::Array(values) => values,
            other => return Err(D::Error::custom(format!("expected a Set, found {other}"))),
        };
        Ok(values.into_iter().collect())
    }
}

/// A number as JSON carries it: a plain number, or a `$num` marker for `NaN`, the infinities
/// and `-0`.
pub(crate) fn de_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(Js::of(&value).to_number())
}

pub(crate) fn de_opt_number<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<f64>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let js = Js::of(&value);
    Ok(if js.is_undefined() {
        None
    } else {
        Some(js.to_number())
    })
}

/// The `undefined` marker, for a field whose absence the TypeScript reads differently from
/// `null`.
pub(crate) fn undefined() -> Value {
    eo_js::undefined_value()
}

/// A JS number as JSON again.
pub(crate) fn num(n: f64) -> Value {
    eo_js::number_value(n)
}

/// `a.localeCompare(b)`, with V8's default locale: an approximation of the ICU root collation
/// for the scripts EO's ids, kinds and names are written in.
///
/// The same rules `rust/context-rs` sorts a comment thread by, which keeps them private to its
/// port; copied here rather than reached into, so the two stay identical by being one text.
pub(crate) fn locale_compare(a: &str, b: &str) -> f64 {
    collate(a, b)
}

/// Accented letters and the base and combining mark they decompose to (NFD), per mark.
const COMPOSED: [(char, &str, &str); 8] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{301}',
        "AEIOUYaeiouyΑΕΗΙΟΥΩαεηιουω",
        "ÁÉÍÓÚÝáéíóúýΆΈΉΊΌΎΏάέήίόύώ",
    ),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{307}', "I", "İ"),
    ('\u{308}', "AEIOUaeiouyΙΥιυ", "ÄËÏÖÜäëïöüÿΪΫϊϋ"),
    ('\u{30A}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];
/// Whitespace, then punctuation and ASCII symbols, in CLDR root order.
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
/// The combining marks whose secondary order is not their code point order.
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

/// The collation elements of one character, as `[primary, secondary, tertiary]`.
fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return; // ignorable: controls and format characters, the byte order mark among them
    }
    if (0x300..=0x36F).contains(&cp) {
        let rank = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + i as u32);
        out.push([0, rank, COMMON]);
        return;
    }
    for (mark, bases, composed) in if c.is_ascii() { &[][..] } else { &COMPOSED } {
        if let Some(i) = composed.chars().position(|x| x == c) {
            weights(bases.chars().nth(i).unwrap_or(c), out);
            weights(*mark, out);
            return;
        }
    }
    if c == 'ß' {
        out.extend([[0x30_0000 + 18 * 2, COMMON, COMMON + 2]; 2]);
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let tertiary = match c {
        'ς' => COMMON + 2,
        _ if lower == c => COMMON,
        _ => COMMON + 1,
    };
    let lc = u32::from(lower);
    let primary = if lower.is_ascii_lowercase() {
        0x30_0000 + (lc - u32::from('a')) * 2
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + i as u32
    } else if c == '$' {
        0x1F_0000 // currency: after the other symbols
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x32_0000 + kana,
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp // other symbols, emoji among them: after punctuation, before digits
    };
    out.push([primary, COMMON, tertiary]);
}

fn collate(a: &str, b: &str) -> f64 {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return match a.cmp(b) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        }; // digits, then letters, with nothing at the lower levels: byte order is the order
    }
    let elements = |s: &str| {
        let mut out = Vec::new();
        s.chars().for_each(|c| weights(c, &mut out));
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        match order {
            std::cmp::Ordering::Less => return -1.0,
            std::cmp::Ordering::Greater => return 1.0,
            std::cmp::Ordering::Equal => {}
        }
    }
    0.0
}

/// `a.localeCompare(b)` on two values read from the input: `localeCompare` is a string's, so
/// anything else throws as the original would.
pub(crate) fn locale_compare_values(a: &Js<'_>, b: &Js<'_>, name: &str) -> JsResult<f64> {
    a.get("localeCompare")?;
    match a.as_string() {
        Some(a) => Ok(locale_compare(&a, &b.to_js_string())),
        None => Err(format!("TypeError: {name}.localeCompare is not a function")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_map_reads_every_spelling_and_keeps_its_order() {
        let map: JsMap<Value> =
            serde_json::from_value(json!({ "$map": [["b", 1], ["a", 2], ["b", 3]] })).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.get_str("b"), Some(&json!(3)));
        assert_eq!(
            map.keys().cloned().collect::<Vec<_>>(),
            [json!("b"), json!("a")]
        );
        let plain: JsMap<Value> = serde_json::from_value(json!({ "x": true })).unwrap();
        assert_eq!(plain.get_str("x"), Some(&json!(true)));
    }

    #[test]
    fn a_set_compares_by_same_value_zero() {
        let set: JsSet =
            serde_json::from_value(json!({ "$set": [0, "a", { "$num": "NaN" }] })).unwrap();
        assert!(set.has(&Js::owned(json!({ "$num": "-0" }))));
        assert!(set.has(&Js::owned(json!({ "$num": "NaN" }))));
        assert!(set.has_str("a"));
        assert!(!set.has_str("0"));
    }

    #[test]
    fn locale_compare_reads_case_after_letters() {
        assert!(locale_compare("a", "B") < 0.0);
        assert!(locale_compare("b", "A") > 0.0);
        assert_eq!(locale_compare("x", "x"), 0.0);
    }
}
