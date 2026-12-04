//! The Rust port of `packages/engine/src/dag.ts`: dependency graphs between items.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `Map` and `Set` keys follow
//! SameValueZero (`Key`), and a `Set` keeps insertion order (`IndexMap`).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, lt};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::hash::{BuildHasherDefault, Hasher};

/// FxHash (rustc's hasher): these maps hold one call's ids and nothing outlives the call, so
/// SipHash's flood resistance buys nothing and costs most of the walk.
#[derive(Default)]
struct Fx(u64);

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

type FxBuild = BuildHasherDefault<Fx>;
type HashMap<K, V> = std::collections::HashMap<K, V, FxBuild>;
type HashSet<K> = std::collections::HashSet<K, FxBuild>;
type IndexMap<K, V> = indexmap::IndexMap<K, V, FxBuild>;

/// A `Map`/`Set` key under SameValueZero: primitives by value, objects by identity.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key<'v> {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    /// A well-formed string, by its text: equal as UTF-8 exactly when equal as UTF-16.
    Text(Cow<'v, str>),
    /// A string holding a lone surrogate (a `$utf16` marker), by its code units.
    Str(Vec<u16>),
    Ref(usize),
}

const NAN_KEY: Key<'static> = Key::Num(0x7ff8_0000_0000_0000);

fn key<'v>(v: &Js<'v>) -> Key<'v> {
    if let Some(Value::String(s)) = v.input_json() {
        return Key::Text(Cow::Borrowed(s));
    }
    if let Some(Value::String(s)) = v.json() {
        return Key::Text(Cow::Owned(s.clone()));
    }
    match v.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        // SameValueZero: -0 is 0, and every NaN is the same key.
        Kind::Number(0.0) => Key::Num(0),
        Kind::Number(n) if n.is_nan() => NAN_KEY,
        Kind::Number(n) => Key::Num(n.to_bits()),
        Kind::String(u) => Key::Str(u),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(v.json().map_or(0, |j| std::ptr::from_ref(j) as usize))
        }
    }
}

/// `a === b` for two keyed values: SameValueZero, except that NaN equals nothing.
fn strict_key(a: &Key<'_>, b: &Key<'_>) -> bool {
    a == b && *a != NAN_KEY
}

/// A value as a `Set` stores it: `-0` becomes `0`.
fn as_key_value<'v>(v: &Js<'v>) -> Js<'v> {
    match v.kind() {
        Kind::Number(0.0) => Js::owned(json!(0)),
        _ => v.clone(),
    }
}

/// `value[name]`, keeping the input's lifetime (and so its identity) for object properties.
fn prop<'v>(v: &'v Value, name: &str) -> Result<Js<'v>, String> {
    // An object with more than one key can be no marker: read the field directly.
    if let Value::Object(o) = v
        && o.len() > 1
    {
        return Ok(Js::opt(o.get(name)));
    }
    let js = Js::of(v);
    if let Kind::Object(_) = js.kind() {
        return Ok(Js::opt(v.as_object().and_then(|o| o.get(name))));
    }
    Ok(Js::owned(js.get(name)?.to_value()))
}

/// What `for (const x of value)` and `[...value]` walk: an array's elements, a string's code
/// points; anything else is not iterable.
fn iterate<'v>(v: &'v Value, name: &str) -> Result<Cow<'v, [Value]>, String> {
    if let Value::Array(a) = v {
        return Ok(Cow::Borrowed(a));
    }
    match Js::of(v).kind() {
        Kind::String(u) => Ok(Cow::Owned(
            char::decode_utf16(u.iter().copied())
                .map(|c| {
                    c.map_or_else(
                        |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                        |c| Value::String(c.to_string()),
                    )
                })
                .collect(),
        )),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// The edges as references, so a walk borrows them instead of copying each one.
fn refs(edges: &[Value]) -> Vec<&Value> {
    edges.iter().collect()
}

type Adjacency<'v> = HashMap<Key<'v>, Vec<Js<'v>>>;

fn build_adjacency<'v>(edges: &[&'v Value]) -> Result<Adjacency<'v>, String> {
    let mut adjacency: Adjacency<'v> = HashMap::default();
    for edge in edges {
        let from = key(&prop(edge, "itemId")?);
        let to = prop(edge, "dependsOnId")?;
        adjacency.entry(from).or_default().push(to);
    }
    Ok(adjacency)
}

#[derive(Clone, Copy, PartialEq)]
enum Color {
    Gray,
    Black,
}

struct Walk<'v> {
    adjacency: Adjacency<'v>,
    color: HashMap<Key<'v>, Color>,
    stack: Vec<(Key<'v>, Js<'v>)>,
}

impl<'v> Walk<'v> {
    fn visit(&mut self, node: Js<'v>) -> Option<Vec<Js<'v>>> {
        let node_key = key(&node);
        self.color.insert(node_key.clone(), Color::Gray);
        self.stack.push((node_key.clone(), node));

        let nexts = self.adjacency.get(&node_key).cloned().unwrap_or_default();
        for next in nexts {
            let next_key = key(&next);
            match self.color.get(&next_key) {
                None => {
                    if let Some(found) = self.visit(next) {
                        return Some(found);
                    }
                }
                Some(Color::Gray) => {
                    // `stack.indexOf` is `===`: -1 (NaN) slices from the last element.
                    let len = self.stack.len();
                    let start = self
                        .stack
                        .iter()
                        .position(|(k, _)| strict_key(k, &next_key))
                        .unwrap_or(len.saturating_sub(1));
                    let mut cycle: Vec<Js<'v>> =
                        self.stack[start..].iter().map(|(_, v)| v.clone()).collect();
                    cycle.push(next);
                    return Some(cycle);
                }
                Some(Color::Black) => {}
            }
        }

        self.stack.pop();
        self.color.insert(node_key, Color::Black);
        None
    }
}

/// `detectCycle` over edges already iterated.
fn detect<'v>(edges: &[&'v Value]) -> Result<Option<Vec<Js<'v>>>, String> {
    let adjacency = build_adjacency(edges)?;
    let mut nodes: IndexMap<Key<'v>, Js<'v>> = IndexMap::default();
    for edge in edges {
        for end in [prop(edge, "itemId")?, prop(edge, "dependsOnId")?] {
            nodes.entry(key(&end)).or_insert_with(|| as_key_value(&end));
        }
    }
    let mut walk = Walk {
        adjacency,
        color: HashMap::default(),
        stack: Vec::new(),
    };
    for (node_key, node) in nodes {
        if !walk.color.contains_key(&node_key)
            && let Some(found) = walk.visit(node)
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn cycle_value(cycle: Option<Vec<Js<'_>>>) -> Value {
    cycle.map_or(Value::Null, |c| c.iter().map(Js::to_value).collect())
}

/// Port of `detectCycle` (`packages/engine/src/dag.ts:31`).
pub fn detect_cycle(edges: Value) -> Result<Value, String> {
    let edges = iterate(&edges, "edges")?;
    Ok(cycle_value(detect(&refs(&edges))?))
}

/// Any JS value, read as a `Value`. A type of its own only so that the generated binary wire,
/// which has no way to return a `Set`, leaves `dependencyClosure` on the JSON bridge, where
/// the `{"$set": [..]}` result becomes the `Set` the original returns.
pub struct JsAny(pub Value);

impl<'de> serde::Deserialize<'de> for JsAny {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(JsAny)
    }
}

/// Port of `dependencyClosure` (`packages/engine/src/dag.ts:86`).
pub fn dependency_closure(edges: JsAny, item_id: Value) -> Result<Value, String> {
    let edges = iterate(&edges.0, "edges")?;
    let adjacency = build_adjacency(&refs(&edges))?;
    let item_id = Js::of(&item_id);
    let mut seen: IndexMap<Key<'_>, Js<'_>> = IndexMap::default();
    let mut queue: Vec<Js<'_>> = adjacency.get(&key(&item_id)).cloned().unwrap_or_default();

    while let Some(next) = queue.pop() {
        let next_key = key(&next);
        if seen.contains_key(&next_key) || next.strict_eq(&item_id) {
            continue;
        }
        seen.insert(next_key.clone(), as_key_value(&next));
        queue.extend(adjacency.get(&next_key).cloned().unwrap_or_default());
    }

    let members: Vec<Value> = seen.values().map(Js::to_value).collect();
    Ok(json!({ "$set": members }))
}

/// `cycle.join(" → ")`, in UTF-16 code units.
fn join_cycle(cycle: &[Js<'_>]) -> Value {
    let mut out: Vec<u16> = Vec::new();
    for (i, part) in cycle.iter().enumerate() {
        if i > 0 {
            out.extend(" → ".encode_utf16());
        }
        match part.kind() {
            Kind::Undefined | Kind::Null => {}
            Kind::String(u) => out.extend(u),
            _ => out.extend(part.to_js_string().encode_utf16()),
        }
    }
    crate::js::utf16_string(&out)
}

/// Port of `formatCyclePath` (`packages/engine/src/dag.ts:102`).
pub fn format_cycle_path(cycle: Value) -> Result<Value, String> {
    let parts = Js::of(&cycle);
    let parts = parts.array_for("join", "cycle")?;
    Ok(join_cycle(&parts.iter().map(Js::of).collect::<Vec<_>>()))
}

/// Port of `wouldCreateCycle` (`packages/engine/src/dag.ts:107`).
pub fn would_create_cycle(edges: Value, candidate: Value) -> Result<bool, String> {
    let edges = iterate(&edges, "edges")?;
    let mut all = refs(&edges);
    all.push(&candidate);
    Ok(detect(&all)?.is_some())
}

/// `items.map((item) => item.id)`, with `map`'s errors.
fn ids(items: &Value) -> Result<Vec<(&Value, Key<'_>)>, String> {
    let list = match items {
        Value::Array(a) => a.as_slice(),
        _ => {
            Js::of(items).array_for("map", "items")?;
            &[]
        }
    };
    list.iter()
        .map(|item| Ok((item, key(&prop(item, "id")?))))
        .collect()
}

/// Port of `readySet` (`packages/engine/src/dag.ts:118`).
pub fn ready_set(items: Value, edges: Value) -> Result<Value, String> {
    let items = ids(&items)?;
    let active_ids: HashSet<&Key<'_>> = items.iter().map(|(_, id)| id).collect();
    let edges = iterate(&edges, "edges")?;
    let adjacency = build_adjacency(&refs(&edges))?;

    Ok(items
        .iter()
        .filter(|(_, id)| {
            adjacency
                .get(id)
                .is_none_or(|deps| deps.iter().all(|dep| !active_ids.contains(&key(dep))))
        })
        .map(|(item, _)| (*item).clone())
        .collect())
}

/// Port of `topoOrder` (`packages/engine/src/dag.ts:132`).
pub fn topo_order(items: Value, edges: Value) -> Result<Value, String> {
    let edges = iterate(&edges, "edges")?;
    if let Some(cycle) = detect(&refs(&edges))? {
        let path = Js::owned(join_cycle(&cycle)).to_js_string();
        return Err(format!("topoOrder: cycle detected: {path}"));
    }

    let items = ids(&items)?;
    let by_id: HashMap<&Key<'_>, &Value> = items.iter().map(|(item, id)| (id, *item)).collect();
    let mut dependents: HashMap<Key<'_>, Vec<Key<'_>>> = HashMap::default(); // dependsOnId -> [itemId, ...]
    let mut remaining_dep_count: HashMap<Key<'_>, f64> = HashMap::default();

    for (_, id) in &items {
        remaining_dep_count.insert(id.clone(), 0.0);
    }
    for edge in edges.iter() {
        let (from, to) = (
            key(&prop(edge, "itemId")?),
            key(&prop(edge, "dependsOnId")?),
        );
        if !by_id.contains_key(&from) || !by_id.contains_key(&to) {
            continue; // dep outside this set
        }
        *remaining_dep_count.entry(from.clone()).or_insert(0.0) += 1.0;
        dependents.entry(to).or_default().push(from);
    }

    let mut queue: VecDeque<Key<'_>> = items
        .iter()
        .filter(|(_, id)| remaining_dep_count.get(id) == Some(&0.0))
        .map(|(_, id)| id.clone())
        .collect();
    let mut ordered: Vec<Value> = Vec::new();

    while let Some(id) = queue.pop_front() {
        // INFALLIBLE: every id in the queue is an item's id, so `byId` holds it.
        if let Some(item) = by_id.get(&id) {
            ordered.push((*item).clone());
        }
        for dependent_id in dependents.get(&id).cloned().unwrap_or_default() {
            let remaining = remaining_dep_count
                .get(&dependent_id)
                .copied()
                .unwrap_or(0.0)
                - 1.0;
            remaining_dep_count.insert(dependent_id.clone(), remaining);
            if remaining == 0.0 {
                queue.push_back(dependent_id);
            }
        }
    }

    Ok(Value::Array(ordered))
}

/// `./src/` and `src` are the same place; comparing them as strings says otherwise.
fn normalise_path(path: &Js<'_>) -> Result<Vec<u16>, String> {
    let Kind::String(units) = path.kind() else {
        if path.is_nullish() {
            path.get("trim")?;
        }
        return Err("TypeError: path.trim is not a function".into());
    };
    let mut p = trim(&units);
    if p.starts_with(&[u16::from(b'.'), u16::from(b'/')]) {
        p = &p[2..];
    }
    while p.last() == Some(&u16::from(b'/')) {
        p = &p[..p.len() - 1];
    }
    Ok(p.to_vec())
}

/// `String.prototype.trim`, on code units.
fn trim(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |e| e + 1);
    &units[start..end.max(start)]
}

fn overlap(a: &Js<'_>, b: &Js<'_>) -> Result<bool, String> {
    let left = normalise_path(a)?;
    let right = normalise_path(b)?;
    if left.is_empty() || right.is_empty() {
        return Ok(false);
    }
    let under = |p: &[u16], base: &[u16]| {
        p.len() > base.len() && p.starts_with(base) && p[base.len()] == u16::from(b'/')
    };
    Ok(left == right || under(&left, &right) || under(&right, &left))
}

/// Port of `touchesOverlap` (`packages/engine/src/dag.ts:198`).
pub fn touches_overlap(a: String, b: String) -> Result<bool, String> {
    overlap(&Js::owned(Value::String(a)), &Js::owned(Value::String(b)))
}

/// Port of `touchesOf` (`packages/engine/src/dag.ts:213`).
pub fn touches_of(item: Value) -> Result<Value, String> {
    let item = Js::of(&item);
    let spec = item.get("spec")?;
    let raw = if spec.is_nullish() {
        Js::UNDEFINED
    } else {
        spec.get("touches")?
    };
    let Some(Value::Array(raw)) = raw.json() else {
        return Ok(json!([]));
    };
    Ok(raw
        .iter()
        .filter(|path| match Js::of(path).kind() {
            Kind::String(u) => !trim(&u).is_empty(),
            _ => false,
        })
        .cloned()
        .collect())
}

/// `stories[i]`: an array's element, a string's code unit, an object's property.
fn at<'v>(stories: &'v Js<'v>, i: usize) -> Result<Js<'v>, String> {
    if let Kind::String(u) = stories.kind() {
        return Ok(u
            .get(i)
            .map_or(Js::UNDEFINED, |c| Js::owned(crate::js::utf16_string(&[*c]))));
    }
    stories.get(&i.to_string())
}

/// Port of `deriveDepsFromTouches` (`packages/engine/src/dag.ts:226`).
pub fn derive_deps_from_touches(stories: Value) -> Result<Value, String> {
    let stories = Js::of(&stories);
    let mut dependencies: Vec<Value> = Vec::new();

    let mut i = 0usize;
    while lt(&Js::owned(json!(i)), &stories.get("length")?) {
        for j in 0..i {
            let overlaps = at(&stories, i)?
                .get("touches")?
                .some("stories[i].touches", |path| {
                    at(&stories, j)?
                        .get("touches")?
                        .some("stories[j].touches", |other| overlap(path, other))
                })?;
            if overlaps {
                dependencies.push(json!({ "storyIndex": i, "dependsOnIndex": j }));
            }
        }
        i += 1;
    }

    Ok(Value::Array(dependencies))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(a: &str, b: &str) -> Value {
        json!({ "itemId": a, "dependsOnId": b })
    }

    #[test]
    fn finds_a_cycle_as_a_path() {
        let edges = json!([edge("A", "B"), edge("B", "C"), edge("C", "A")]);
        assert_eq!(detect_cycle(edges).unwrap(), json!(["A", "B", "C", "A"]));
        assert_eq!(detect_cycle(json!([edge("A", "B")])).unwrap(), Value::Null);
        assert!(detect_cycle(json!(3)).is_err());
    }

    #[test]
    fn closure_excludes_the_item() {
        let edges = json!([edge("C", "B"), edge("B", "A"), edge("A", "C")]);
        assert_eq!(
            dependency_closure(JsAny(edges), json!("C")).unwrap(),
            json!({ "$set": ["B", "A"] })
        );
    }

    #[test]
    fn topo_order_puts_dependencies_first() {
        let items = json!([{ "id": "b" }, { "id": "a" }]);
        let out = topo_order(items, json!([edge("b", "a")])).unwrap();
        assert_eq!(out, json!([{ "id": "a" }, { "id": "b" }]));
        let err = topo_order(json!([]), json!([edge("A", "B"), edge("B", "A")])).unwrap_err();
        assert_eq!(err, "topoOrder: cycle detected: A → B → A");
    }

    #[test]
    fn overlap_is_by_path_prefix() {
        assert!(touches_overlap("./src/".into(), "src/router.js".into()).unwrap());
        assert!(!touches_overlap("src/a".into(), "src/abc".into()).unwrap());
        assert!(!touches_overlap("  ".into(), "src".into()).unwrap());
    }

    #[test]
    fn derives_deps_and_reads_touches() {
        let stories =
            json!([{ "touches": ["src/"] }, { "touches": ["x"] }, { "touches": ["src/a"] }]);
        assert_eq!(
            derive_deps_from_touches(stories).unwrap(),
            json!([{ "storyIndex": 2, "dependsOnIndex": 0 }])
        );
        assert_eq!(
            touches_of(json!({ "spec": { "touches": ["a", " ", 3] } })).unwrap(),
            json!(["a"])
        );
        assert!(touches_of(Value::Null).is_err());
    }
}
