//! `packages/engine/src/scheduler.ts`, native: `tick` and the dispatch checks it shares with the
//! screens that explain a card (`dispatchBlocker`, `dispatchBlockers`, `hasDispatchableItem`),
//! and the overlap hold (`touchesHold`, `touchesHolds`, `touchesHoldsOver`).
//!
//! The two callbacks a host hands the TypeScript — `capacityKeyOf` and `dispatchGate` — are
//! closures here, asked the same questions in the same order: the recordings hold the order
//! as well as the answers (`tests/replay.rs`). Everything else is data. The items, steps,
//! agents, runs and edges are the TypeScript's objects as JSON, read with JavaScript's
//! semantics (`eo_js`), so a field the host left out answers as it answered there.
//!
//! Pure, as the TypeScript is (invariant 2): no clock, no I/O. Concurrency stays at what the
//! host's `limits` say, and the one exception is the host's own (`uncapped_roles`, EO-616):
//! invariant 10 is the caller's configuration, never a default here.

use crate::js::{
    JsMap, JsResult, JsSet, de_number, de_opt_number, field, field_key, is, is_null, key,
    locale_compare_values, object, spread_into, truthy,
};
use eo_js::Js;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Which capacity bucket an item's run consumes (`CapacityKeyOf`): a string, or `null` for
/// none. Equal answers share a bucket.
pub type CapacityKeyOf<'a> = Box<dyn Fn(&Value) -> JsResult<Value> + 'a>;

/// The installed pack's reason a step may not run against an item (`DispatchGate`): a refusal
/// object with a `kind`, or `null`. Asked with the item and its step.
pub type DispatchGate<'a> = Box<dyn Fn(&Value, &Value) -> JsResult<Value> + 'a>;

/// `touchesHolds`' `stepFor`: the step an item stands on, or none.
pub type StepFor<'a> = Box<dyn Fn(&Value) -> JsResult<Option<Value>> + 'a>;

/// `touchesHolds`' `placeOf`: the place an item works in now, `null` for none shared.
pub type PlaceOf<'a> = Box<dyn Fn(&Value) -> JsResult<Value> + 'a>;

/// `touchesHolds`' `waitsOnDependencies`: the items an edge that holds this one points at.
pub type WaitsOnDependencies<'a> = Box<dyn Fn(&Value) -> JsResult<Vec<Value>> + 'a>;

type WaitsOn<'r> = &'r dyn Fn(&Value) -> JsResult<Vec<Value>>;

/// What decides *whether* an item may be dispatched (`EligibilityInput`). Every field reads as
/// the TypeScript's does; a `Map` or `Set` is a [`JsMap`] or a [`JsSet`].
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EligibilityInput<'a> {
    pub items: Vec<Value>,
    pub deps: Vec<Value>,
    pub arrivals: Option<JsMap<JsSet>>,
    pub dependency_items: Option<Vec<Value>>,
    pub retry_after: Option<JsMap<Value>>,
    pub watching_until: Option<JsMap<Value>>,
    pub watches_held: Option<JsMap<Value>>,
    pub route_limit_holds: Option<JsMap<Value>>,
    pub steps: Vec<Value>,
    pub steps_by_item: Option<JsMap<Value>>,
    pub agents: Vec<Value>,
    pub active_runs: Vec<Value>,
    pub awaiting_input: JsSet,
    pub held_item_ids: JsSet,
    pub dispatched_in: Option<JsMap<JsSet>>,
    pub claimed_in: Option<JsMap<JsSet>>,
    pub paused: bool,
    pub pause_exempt_roles: Option<JsSet>,
    #[serde(skip)]
    pub capacity_key_of: Option<CapacityKeyOf<'a>>,
    #[serde(skip)]
    pub dispatch_gate: Option<DispatchGate<'a>>,
}

/// The three caps (`TickInput.limits`).
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(deserialize_with = "de_number")]
    pub global_concurrency: f64,
    #[serde(deserialize_with = "de_number")]
    pub per_agent_concurrency: f64,
    #[serde(deserialize_with = "de_number")]
    pub per_repository_concurrency: f64,
}

/// `TickInput`: eligibility, and what decides whether there is room now.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TickInput<'a> {
    #[serde(flatten)]
    pub eligibility: EligibilityInput<'a>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default, deserialize_with = "de_opt_number")]
    pub reserved_slots: Option<f64>,
    #[serde(default)]
    pub uncapped_roles: Option<JsSet>,
    #[serde(default)]
    pub first_in_line: Option<JsSet>,
}

/// One dispatch `tick` hands back: the item, the agent (none on a builtin or module step), the
/// action and the step it came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    pub item: Value,
    pub agent: Option<Value>,
    pub action: Value,
    pub step_id: Value,
}

/// An item `dispatchBlockers` found blocked, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Blocked {
    pub item: Value,
    pub blocker: Value,
}

/// An item in flight with the paths it declared (`TouchesClaim`).
#[derive(Clone, Debug, Deserialize)]
pub struct TouchesClaim {
    pub item: Value,
    pub touches: Vec<String>,
}

fn touches_of(item: &Value) -> JsResult<Vec<String>> {
    let touches = dag_rs::port::touches_of(item.clone())?;
    Ok(touches
        .as_array()
        .map(|paths| paths.iter().filter_map(|p| Js::of(p).as_string()).collect())
        .unwrap_or_default())
}

fn touches_overlap(a: &str, b: &str) -> JsResult<bool> {
    dag_rs::port::touches_overlap(a.to_owned(), b.to_owned())
}

/// `a.createdAt - b.createdAt || a.id.localeCompare(b.id)`, the order the oldest is found by.
fn oldest_first(a: &Value, b: &Value, name: &str) -> JsResult<f64> {
    let by_time = Js::of(a).get("createdAt")?.to_number() - Js::of(b).get("createdAt")?.to_number();
    if by_time != 0.0 && !by_time.is_nan() {
        return Ok(by_time);
    }
    locale_compare_values(&Js::of(a).get("id")?, &Js::of(b).get("id")?, name)
}

/// `Math.max(a, b)`: NaN wins.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// Port of `touchesHold`: the in-flight claim whose paths overlap this item's, oldest first,
/// unless `related` joins the two by dependency edges.
pub fn touches_hold(
    item: &Value,
    in_flight: &[TouchesClaim],
    related: &dyn Fn(&Value, &Value) -> JsResult<bool>,
) -> JsResult<Option<Value>> {
    let claims: Vec<(&Value, &[String])> = in_flight
        .iter()
        .map(|claim| (&claim.item, claim.touches.as_slice()))
        .collect();
    hold_among(item, claims, related)
}

fn hold_among(
    item: &Value,
    mut ordered: Vec<(&Value, &[String])>,
    related: &dyn Fn(&Value, &Value) -> JsResult<bool>,
) -> JsResult<Option<Value>> {
    let own = touches_of(item)?;
    if own.is_empty() {
        return Ok(None);
    }
    eo_js::sort(&mut ordered, |a, b| oldest_first(a.0, b.0, "a.item.id"))?;
    let id = field(item, "id")?;
    for (holder, touches) in ordered {
        let holder_id = field(holder, "id")?;
        if Js::of(&holder_id).strict_eq(&Js::of(&id)) || related(&id, &holder_id)? {
            continue;
        }
        for path in &own {
            let mut found = None;
            for other in touches {
                if touches_overlap(path, other)? {
                    found = Some(other);
                    break;
                }
            }
            if let Some(holder_path) = found {
                return Ok(Some(object([
                    ("holderId", holder_id),
                    ("path", json!(path)),
                    ("holderPath", json!(holder_path)),
                ])));
            }
        }
    }
    Ok(None)
}

/// What the overlap hold asks of whoever built it: the step an item stands on, the place it
/// works in, and where each item was dispatched.
trait OverlapFacts {
    fn step_for(&self, item: &Value) -> JsResult<Option<Value>>;
    fn place_of(&self, item: &Value) -> JsResult<Value>;
    fn dispatched_in(&self) -> Option<&JsMap<JsSet>>;
}

/// `dependencyLinked`: whether a path of edges joins two items, either way.
struct DependencyLinked {
    out: HashMap<String, Vec<String>>,
    reached: RefCell<HashMap<String, Rc<HashSet<String>>>>,
}

impl DependencyLinked {
    fn new(deps: &[Value]) -> JsResult<Self> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for edge in deps {
            out.entry(field_key(edge, "itemId")?)
                .or_default()
                .push(field_key(edge, "dependsOnId")?);
        }
        Ok(DependencyLinked {
            out,
            reached: RefCell::new(HashMap::new()),
        })
    }

    fn reachable(&self, from: &str) -> Rc<HashSet<String>> {
        if let Some(known) = self.reached.borrow().get(from) {
            return Rc::clone(known);
        }
        let mut seen = HashSet::new();
        let mut stack: Vec<String> = self.out.get(from).cloned().unwrap_or_default();
        while let Some(next) = stack.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            stack.extend(self.out.get(&next).cloned().unwrap_or_default());
        }
        let seen = Rc::new(seen);
        self.reached
            .borrow_mut()
            .insert(from.to_owned(), Rc::clone(&seen));
        seen
    }

    fn related(&self, a: &str, b: &str) -> bool {
        self.reachable(a).contains(b) || self.reachable(b).contains(a)
    }
}

/// One claim in a place: the item, its id's key, and its paths.
#[derive(Clone)]
struct Claim {
    item: Value,
    id: String,
    touches: Vec<String>,
}

/// The overlap hold's own state (`touchesHolds`' closure), built once.
struct Overlap {
    related: DependencyLinked,
    claims_by_place: HashMap<String, Vec<Claim>>,
    goes_first_past: HashMap<String, HashSet<String>>,
}

impl Overlap {
    fn build(
        items: &[Value],
        facts: &dyn OverlapFacts,
        claimed_in: Option<&JsMap<JsSet>>,
        deps: &[Value],
        waits_on_dependencies: Option<WaitsOn<'_>>,
    ) -> JsResult<Self> {
        let mut overlap = Overlap {
            related: DependencyLinked::new(deps)?,
            claims_by_place: HashMap::new(),
            goes_first_past: HashMap::new(),
        };
        for item in items {
            let id = Js::of(item).get("id")?.to_value();
            let id = Js::of(&id);
            let mut places: Vec<Value> = Vec::new();
            if let Some(set) = facts.dispatched_in().and_then(|m| m.get(&id)) {
                places.extend(set.iter().cloned());
            }
            if let Some(set) = claimed_in.and_then(|m| m.get(&id)) {
                places.extend(set.iter().cloned());
            }
            if places.is_empty() {
                continue;
            }
            match facts.step_for(item)? {
                Some(step) if !truthy(&step, "isTerminal")? => {}
                _ => continue,
            }
            for place in &places {
                overlap.add_claim(item, place)?;
            }
        }

        // Who waits on whom, and the rings in it.
        let mut overlap_waits: JsMap<Vec<String>> = JsMap::new();
        for item in items {
            let Some(place) = overlap.asked_at(facts, item)? else {
                continue;
            };
            let holders = overlap.overlaps_with(item, &place)?;
            if holders.is_empty() {
                continue;
            }
            overlap_waits.set(Value::String(field_key(item, "id")?), dedup(holders));
        }
        if !overlap_waits.is_empty() {
            let mut by_id: HashMap<String, &Value> = HashMap::new();
            let mut dependency_waits: JsMap<Vec<String>> = JsMap::new();
            for item in items {
                let id = field_key(item, "id")?;
                by_id.insert(id.clone(), item);
                match facts.step_for(item)? {
                    Some(step) if !truthy(&step, "isTerminal")? && !is(&step, "type", "user")? => {}
                    _ => continue,
                }
                let on = match waits_on_dependencies {
                    Some(waits) => waits(item)?,
                    None => Vec::new(),
                };
                if !on.is_empty() {
                    let on = on.iter().map(|each| key(&Js::of(each))).collect();
                    dependency_waits.set(Value::String(id), dedup(on));
                }
            }
            let mut waits_on: JsMap<Vec<String>> = JsMap::new();
            for id in overlap_waits.keys().chain(dependency_waits.keys()) {
                let js = Js::of(id);
                if waits_on.has(&js) {
                    continue;
                }
                let mut on = overlap_waits.get(&js).cloned().unwrap_or_default();
                on.extend(dependency_waits.get(&js).cloned().unwrap_or_default());
                waits_on.set(id.clone(), on);
            }
            for ring in rings(&waits_on) {
                let in_ring: HashSet<String> = ring.iter().cloned().collect();
                let mut free: Vec<&Value> = Vec::new();
                for id in &ring {
                    let Some(item) = by_id.get(id) else {
                        continue;
                    };
                    let k = Value::String(id.clone());
                    let js = Js::of(&k);
                    let by_overlap = overlap_waits
                        .get(&js)
                        .is_some_and(|on| on.iter().any(|other| in_ring.contains(other)));
                    let by_edge = dependency_waits
                        .get(&js)
                        .is_some_and(|on| on.iter().any(|other| in_ring.contains(other)));
                    if by_overlap && !by_edge {
                        free.push(item);
                    }
                }
                eo_js::sort(&mut free, |a, b| oldest_first(a, b, "a.id"))?;
                if let Some(oldest) = free.first() {
                    overlap
                        .goes_first_past
                        .insert(field_key(oldest, "id")?, in_ring);
                }
            }
        }
        Ok(overlap)
    }

    fn add_claim(&mut self, item: &Value, place: &Value) -> JsResult<()> {
        let touches = touches_of(item)?;
        if touches.is_empty() {
            return Ok(());
        }
        let id = field_key(item, "id")?;
        let claims = self.claims_by_place.entry(key(&Js::of(place))).or_default();
        if !claims.iter().any(|claim| claim.id == id) {
            claims.push(Claim {
                item: item.clone(),
                id,
                touches,
            });
        }
        Ok(())
    }

    /// `askedAt`: the place this item is asked about, or none where the hold does not apply.
    fn asked_at(&self, facts: &dyn OverlapFacts, item: &Value) -> JsResult<Option<Value>> {
        if touches_of(item)?.is_empty() {
            return Ok(None);
        }
        match facts.step_for(item)? {
            Some(step) if !truthy(&step, "isTerminal")? && !is(&step, "type", "user")? => {}
            _ => return Ok(None),
        }
        let place = facts.place_of(item)?;
        if Js::of(&place).is_null() {
            return Ok(None);
        }
        let id = Js::of(item).get("id")?.to_value();
        let dispatched_here = facts
            .dispatched_in()
            .and_then(|m| m.get(&Js::of(&id)))
            .is_some_and(|set| set.has(&Js::of(&place)));
        Ok(if dispatched_here { None } else { Some(place) })
    }

    /// `overlapsWith`'s ids: the claims in this place that overlap the item and are not it.
    fn overlaps_with(&self, item: &Value, place: &Value) -> JsResult<Vec<String>> {
        let own = touches_of(item)?;
        let id = field_key(item, "id")?;
        let mut holders = Vec::new();
        for claim in self
            .claims_by_place
            .get(&key(&Js::of(place)))
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if claim.id == id || self.related.related(&id, &claim.id) {
                continue;
            }
            let mut overlaps = false;
            'paths: for path in &own {
                for other in &claim.touches {
                    if touches_overlap(path, other)? {
                        overlaps = true;
                        break 'paths;
                    }
                }
            }
            if overlaps {
                holders.push(claim.id.clone());
            }
        }
        Ok(holders)
    }

    fn hold_of(&self, facts: &dyn OverlapFacts, item: &Value) -> JsResult<Option<Value>> {
        let Some(place) = self.asked_at(facts, item)? else {
            return Ok(None);
        };
        let past = self.goes_first_past.get(&field_key(item, "id")?);
        let claims: Vec<(&Value, &[String])> = self
            .claims_by_place
            .get(&key(&Js::of(&place)))
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|claim| past.is_none_or(|past| !past.contains(&claim.id)))
            .map(|claim| (&claim.item, claim.touches.as_slice()))
            .collect();
        let related = |a: &Value, b: &Value| -> JsResult<bool> {
            Ok(self.related.related(&key(&Js::of(a)), &key(&Js::of(b))))
        };
        hold_among(item, claims, &related)
    }

    fn claim(&mut self, facts: &dyn OverlapFacts, item: &Value) -> JsResult<()> {
        let place = facts.place_of(item)?;
        if !Js::of(&place).is_null() {
            self.add_claim(item, &place)?;
        }
        Ok(())
    }
}

/// `new Set(list)`'s members, in order.
fn dedup(list: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter(|each| seen.insert(each.clone()))
        .collect()
}

/// `rings`: the strongly connected sets of more than one member in a waits-on graph (Tarjan's).
fn rings(graph: &JsMap<Vec<String>>) -> Vec<Vec<String>> {
    struct Tarjan<'g> {
        graph: &'g JsMap<Vec<String>>,
        counter: usize,
        index: HashMap<String, usize>,
        low: HashMap<String, usize>,
        on_stack: HashSet<String>,
        stack: Vec<String>,
        found: Vec<Vec<String>>,
    }
    impl Tarjan<'_> {
        fn edges(&self, node: &str) -> Vec<String> {
            self.graph.get_str(node).cloned().unwrap_or_default()
        }
        fn visit(&mut self, node: &str) {
            self.index.insert(node.to_owned(), self.counter);
            self.low.insert(node.to_owned(), self.counter);
            self.counter += 1;
            self.stack.push(node.to_owned());
            self.on_stack.insert(node.to_owned());
            for next in self.edges(node) {
                if self.graph.get_str(&next).is_none() {
                    continue; // waits on nobody, so in no ring
                }
                if !self.index.contains_key(&next) {
                    self.visit(&next);
                    let low = self.low[node].min(self.low[&next]);
                    self.low.insert(node.to_owned(), low);
                } else if self.on_stack.contains(&next) {
                    let low = self.low[node].min(self.index[&next]);
                    self.low.insert(node.to_owned(), low);
                }
            }
            if self.low[node] != self.index[node] {
                return;
            }
            let mut ring = Vec::new();
            while let Some(member) = self.stack.pop() {
                self.on_stack.remove(&member);
                let done = member == node;
                ring.push(member);
                if done {
                    break;
                }
            }
            if ring.len() > 1 {
                self.found.push(ring);
            }
        }
    }
    let mut tarjan = Tarjan {
        graph,
        counter: 0,
        index: HashMap::new(),
        low: HashMap::new(),
        on_stack: HashSet::new(),
        stack: Vec::new(),
        found: Vec::new(),
    };
    for node in graph.keys() {
        let node = node.as_str().unwrap_or_default().to_owned();
        if !tarjan.index.contains_key(&node) {
            tarjan.visit(&node);
        }
    }
    tarjan.found
}

/// What `touchesHolds` reads (`TouchesHoldsInput`), its lookups as closures.
pub struct TouchesHoldsInput<'a> {
    pub items: Vec<Value>,
    pub step_for: StepFor<'a>,
    pub dispatched_in: JsMap<JsSet>,
    pub claimed_in: Option<JsMap<JsSet>>,
    pub place_of: PlaceOf<'a>,
    pub deps: Vec<Value>,
    pub waits_on_dependencies: Option<WaitsOnDependencies<'a>>,
}

struct ClosureFacts<'r, 'a>(&'r TouchesHoldsInput<'a>);

impl OverlapFacts for ClosureFacts<'_, '_> {
    fn step_for(&self, item: &Value) -> JsResult<Option<Value>> {
        (self.0.step_for)(item)
    }
    fn place_of(&self, item: &Value) -> JsResult<Value> {
        (self.0.place_of)(item)
    }
    fn dispatched_in(&self) -> Option<&JsMap<JsSet>> {
        Some(&self.0.dispatched_in)
    }
}

/// The overlap hold over one input (`TouchesHolds`).
pub struct TouchesHolds<'a> {
    input: TouchesHoldsInput<'a>,
    overlap: Overlap,
}

impl TouchesHolds<'_> {
    /// What holds this item back for what it touches, or none.
    pub fn hold_of(&self, item: &Value) -> JsResult<Option<Value>> {
        self.overlap.hold_of(&ClosureFacts(&self.input), item)
    }

    /// Counts an item as in flight where it works now.
    pub fn claim(&mut self, item: &Value) -> JsResult<()> {
        self.overlap.claim(&ClosureFacts(&self.input), item)
    }
}

/// Port of `touchesHolds`: the overlap hold (EO-912) over everything asked about at once.
pub fn touches_holds(input: TouchesHoldsInput<'_>) -> JsResult<TouchesHolds<'_>> {
    let overlap = {
        let facts = ClosureFacts(&input);
        let waits = input.waits_on_dependencies.as_deref();
        Overlap::build(
            &input.items,
            &facts,
            input.claimed_in.as_ref(),
            &input.deps,
            waits,
        )?
    };
    Ok(TouchesHolds { input, overlap })
}

/// What a scheduling question reads an item's step and its dependencies by (`Lookups`).
struct Lookups<'i> {
    steps_by_pipeline: HashMap<String, HashMap<String, &'i Value>>,
    steps_by_item: Option<&'i JsMap<Value>>,
    item_by_id: HashMap<String, &'i Value>,
    dependency_by_id: Option<HashMap<String, &'i Value>>,
    deps_by_item: HashMap<String, Vec<&'i Value>>,
    arrivals: Option<&'i JsMap<JsSet>>,
}

impl<'i> Lookups<'i> {
    fn of(input: &'i EligibilityInput<'_>) -> JsResult<Self> {
        let mut steps_by_pipeline: HashMap<String, HashMap<String, &'i Value>> = HashMap::new();
        for step in &input.steps {
            steps_by_pipeline
                .entry(field_key(step, "pipelineId")?)
                .or_default()
                .insert(field_key(step, "id")?, step);
        }
        let by_id = |items: &'i [Value]| -> JsResult<HashMap<String, &'i Value>> {
            let mut map = HashMap::new();
            for item in items {
                map.insert(field_key(item, "id")?, item);
            }
            Ok(map)
        };
        let item_by_id = by_id(&input.items)?;
        let dependency_by_id = match &input.dependency_items {
            Some(items) => Some(by_id(items)?),
            None => None,
        };
        let mut deps_by_item: HashMap<String, Vec<&'i Value>> = HashMap::new();
        for edge in &input.deps {
            deps_by_item
                .entry(field_key(edge, "itemId")?)
                .or_default()
                .push(edge);
        }
        Ok(Lookups {
            steps_by_pipeline,
            steps_by_item: input.steps_by_item.as_ref(),
            item_by_id,
            dependency_by_id,
            deps_by_item,
            arrivals: input.arrivals.as_ref(),
        })
    }

    /// `stepFor`: the item's own version's step first (EO-327), then its pipeline's.
    fn step_for(&self, item: &Value) -> JsResult<Option<&'i Value>> {
        let this = Js::of(item);
        let pipeline = this.get("pipelineId")?;
        let step = this.get("stepId")?;
        if pipeline.is_null() || step.is_null() {
            return Ok(None);
        }
        if let Some(map) = self.steps_by_item
            && let Some(bound) = map.get(&this.get("id")?)
        {
            let bound_js = Js::of(bound);
            if bound_js.truthy()
                && bound_js.get("pipelineId")?.strict_eq(&pipeline)
                && bound_js.get("id")?.strict_eq(&step)
            {
                return Ok(Some(bound));
            }
        }
        Ok(self
            .steps_by_pipeline
            .get(&key(&pipeline))
            .and_then(|steps| steps.get(&key(&step)))
            .copied())
    }

    /// `hasOpenDep`: whether this edge still holds the item waiting on it (EO-776).
    fn has_open_dep(&self, edge: &Value) -> JsResult<bool> {
        let dependency_key = field_key(edge, "dependsOnId")?;
        let found = match &self.dependency_by_id {
            Some(map) => map.get(&dependency_key),
            None => self.item_by_id.get(&dependency_key),
        };
        let Some(dependency) = found else {
            return Ok(false);
        };
        if let Some(step) = self.step_for(dependency)?
            && truthy(step, "isTerminal")?
        {
            return Ok(false);
        }
        let this = Js::of(edge);
        let wait = this.get("wait")?;
        let gate = if wait.is_nullish() {
            Js::owned(json!("finished"))
        } else {
            wait
        };
        if gate.is_str("none") {
            return Ok(false);
        }
        let wait_step = this.get("waitStepId")?;
        if gate.is_str("reached") && wait_step.truthy() {
            let arrived = self
                .arrivals
                .and_then(|arrivals| arrivals.get_key(&dependency_key))
                .is_some_and(|set| set.has(&wait_step));
            return Ok(!arrived);
        }
        Ok(true)
    }

    /// `waitsOnDependencies`: the items each one waits on by an edge that holds it now.
    fn waits_on(&self, item: &Value) -> JsResult<Vec<Value>> {
        let mut on = Vec::new();
        for edge in self
            .deps_by_item
            .get(&field_key(item, "id")?)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if self.has_open_dep(edge)? {
                on.push(field(edge, "dependsOnId")?);
            }
        }
        Ok(on)
    }
}

struct InputFacts<'r, 'i, 'a> {
    lookups: &'r Lookups<'i>,
    input: &'i EligibilityInput<'a>,
}

impl OverlapFacts for InputFacts<'_, '_, '_> {
    fn step_for(&self, item: &Value) -> JsResult<Option<Value>> {
        Ok(self.lookups.step_for(item)?.cloned())
    }
    fn place_of(&self, item: &Value) -> JsResult<Value> {
        match &self.input.capacity_key_of {
            Some(capacity_key_of) => capacity_key_of(item),
            None => Ok(json!("")),
        }
    }
    fn dispatched_in(&self) -> Option<&JsMap<JsSet>> {
        self.input.dispatched_in.as_ref()
    }
}

/// `overlapOver`: the overlap hold over a scheduling input, with the lookups already built.
fn overlap_over(input: &EligibilityInput<'_>, lookups: &Lookups<'_>) -> JsResult<Overlap> {
    let facts = InputFacts { lookups, input };
    let waits = |item: &Value| lookups.waits_on(item);
    Overlap::build(
        &input.items,
        &facts,
        input.claimed_in.as_ref(),
        &input.deps,
        Some(&waits),
    )
}

/// The overlap hold exactly as `tick` applies it, over the part of its input it reads
/// (`touchesHoldsOver`). Borrows the input it was built from.
pub struct OverlapHolds<'i, 'a> {
    input: &'i EligibilityInput<'a>,
    lookups: Lookups<'i>,
    overlap: Overlap,
}

impl OverlapHolds<'_, '_> {
    pub fn hold_of(&self, item: &Value) -> JsResult<Option<Value>> {
        let facts = InputFacts {
            lookups: &self.lookups,
            input: self.input,
        };
        self.overlap.hold_of(&facts, item)
    }

    pub fn claim(&mut self, item: &Value) -> JsResult<()> {
        let facts = InputFacts {
            lookups: &self.lookups,
            input: self.input,
        };
        self.overlap.claim(&facts, item)
    }
}

/// Port of `touchesHoldsOver`. Reads `items`, `deps`, `steps`, `stepsByItem`,
/// `dependencyItems`, `arrivals`, `dispatchedIn`, `claimedIn` and `capacityKeyOf`.
pub fn touches_holds_over<'i, 'a>(
    input: &'i EligibilityInput<'a>,
) -> JsResult<OverlapHolds<'i, 'a>> {
    let lookups = Lookups::of(input)?;
    let overlap = overlap_over(input, &lookups)?;
    Ok(OverlapHolds {
        input,
        lookups,
        overlap,
    })
}

/// `eligibility`: the lookups every eligibility question needs, built once.
struct Eligibility<'i, 'a> {
    input: &'i EligibilityInput<'a>,
    lookups: Lookups<'i>,
    active_run_item_ids: HashSet<String>,
    agents: Value,
    overlap: Overlap,
}

impl<'i, 'a> Eligibility<'i, 'a> {
    fn new(input: &'i EligibilityInput<'a>) -> JsResult<Self> {
        let lookups = Lookups::of(input)?;
        let mut active_run_item_ids = HashSet::new();
        for run in &input.active_runs {
            active_run_item_ids.insert(field_key(run, "itemId")?);
        }
        let overlap = overlap_over(input, &lookups)?;
        Ok(Eligibility {
            input,
            lookups,
            active_run_item_ids,
            agents: Value::Array(input.agents.clone()),
            overlap,
        })
    }

    fn facts(&self) -> InputFacts<'_, 'i, 'a> {
        InputFacts {
            lookups: &self.lookups,
            input: self.input,
        }
    }

    fn step_agent_kind(&self, step: &Value) -> JsResult<Value> {
        core_domain_rs::port::step_agent_kind(self.agents.clone(), step.clone())
    }

    /// The agent the step names, or none (`stepAgentOf`).
    fn step_agent_of(&self, step: &Value) -> JsResult<Option<Value>> {
        let agent = core_domain_rs::port::step_agent_of(self.agents.clone(), step.clone())?;
        Ok(if Js::of(&agent).truthy() {
            Some(agent)
        } else {
            None
        })
    }

    /// `agentBlocker`: why the agent this step names cannot run this item (EO-875).
    fn agent_blocker(&self, step: &Value, item: &Value) -> JsResult<Option<Value>> {
        if is_null(step, "agentId")? {
            return Ok(Some(json!({ "kind": "no_agent" })));
        }
        let agent = core_domain_rs::port::step_agent_of(self.agents.clone(), step.clone())?;
        if Js::of(&agent).is_undefined() {
            return Ok(Some(object([
                ("kind", json!("agent_unavailable")),
                ("agentId", field(step, "agentId")?),
                ("agentName", Value::Null),
                ("why", json!("missing")),
            ])));
        }
        let Some(why) = core_domain_rs::port::step_agent_refusal(agent.clone(), item.clone())?
        else {
            return Ok(None);
        };
        Ok(Some(object([
            ("kind", json!("agent_unavailable")),
            ("agentId", field(&agent, "id")?),
            ("agentName", field(&agent, "name")?),
            ("why", json!(why)),
        ])))
    }

    /// `heldByPause`: whether the pause stands between this item and a run.
    fn held_by_pause(&self, item: &Value) -> JsResult<bool> {
        if !self.input.paused {
            return Ok(false);
        }
        let kind = match self.lookups.step_for(item)? {
            Some(step) => self.step_agent_kind(step)?,
            None => Value::Null,
        };
        let kind = Js::of(&kind);
        Ok(kind.is_null()
            || !self
                .input
                .pause_exempt_roles
                .as_ref()
                .is_some_and(|roles| roles.has(&kind)))
    }

    /// `blockerFor`: the skip chain, in the order `tick` has always applied it.
    fn blocker_for(&self, item: &Value) -> JsResult<Option<Value>> {
        let Some(step) = self.lookups.step_for(item)? else {
            return Ok(Some(json!({ "kind": "unknown_step" })));
        };
        if is(step, "type", "user")? || truthy(step, "isTerminal")? {
            return Ok(Some(object([
                ("kind", json!("step_not_dispatchable")),
                ("stepId", field(step, "id")?),
            ])));
        }

        let id = Js::of(item).get("id")?.to_value();
        let id = Js::of(&id);
        let id_key = key(&id);
        for edge in self
            .lookups
            .deps_by_item
            .get(&id_key)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if !self.lookups.has_open_dep(edge)? {
                continue;
            }
            let reached = is(edge, "wait", "reached")? && truthy(edge, "waitStepId")?;
            return Ok(Some(object([
                ("kind", json!("open_dependency")),
                ("dependsOnId", field(edge, "dependsOnId")?),
                ("wait", json!(if reached { "reached" } else { "finished" })),
                (
                    "waitStepId",
                    if reached {
                        field(edge, "waitStepId")?
                    } else {
                        Value::Null
                    },
                ),
            ])));
        }

        if let Some(hold) = self.overlap.hold_of(&self.facts(), item)? {
            let mut blocker = json!({ "kind": "touches_overlap" });
            spread_into(&mut blocker, &hold);
            return Ok(Some(blocker));
        }

        if self.input.awaiting_input.has_key(&id_key) {
            return Ok(Some(json!({ "kind": "awaiting_input" })));
        }
        if self.input.held_item_ids.has_key(&id_key) {
            return Ok(Some(json!({ "kind": "held" })));
        }
        if self.active_run_item_ids.contains(&id_key) {
            return Ok(Some(json!({ "kind": "run_active" })));
        }

        let present = |map: &Option<JsMap<Value>>| -> Option<Value> {
            map.as_ref()
                .and_then(|map| map.get_key(&id_key))
                .filter(|value| !Js::of(value).is_undefined())
                .cloned()
        };
        if let Some(overrun) = present(&self.input.route_limit_holds) {
            let mut blocker = json!({ "kind": "route_limit" });
            spread_into(&mut blocker, &overrun);
            return Ok(Some(blocker));
        }
        if let Some(retry_at) = present(&self.input.retry_after) {
            return Ok(Some(json!({ "kind": "retry_backoff", "until": retry_at })));
        }
        let watching = present(&self.input.watching_until);
        if let Some(hold) = present(&self.input.watches_held) {
            let outlasts = match &watching {
                None => true,
                Some(watching) => {
                    is(&hold, "reason", "offline")?
                        || eo_js::gt(
                            &Js::of(&hold).get("until")?,
                            &Js::of(watching).get("nextCheckAt")?,
                        )
                }
            };
            if outlasts {
                let mut blocker = json!({ "kind": "watch_held" });
                spread_into(&mut blocker, &hold);
                return Ok(Some(blocker));
            }
        }
        if let Some(watching) = watching {
            return Ok(Some(object([
                ("kind", json!("watching")),
                ("nextCheckAt", field(&watching, "nextCheckAt")?),
                ("giveUpAt", field(&watching, "giveUpAt")?),
            ])));
        }

        if let Some(gate) = &self.input.dispatch_gate {
            let refusal = gate(item, step)?;
            if Js::of(&refusal).truthy() {
                return Ok(Some(refusal));
            }
        }

        if is(step, "type", "builtin")? || is(step, "type", "module")? {
            return Ok(if is_null(step, "entryAction")? {
                Some(object([
                    ("kind", json!("step_not_dispatchable")),
                    ("stepId", field(step, "id")?),
                ]))
            } else {
                None
            });
        }

        self.agent_blocker(step, item)
    }

    fn claim(&mut self, item: &Value) -> JsResult<()> {
        let facts = InputFacts {
            lookups: &self.lookups,
            input: self.input,
        };
        self.overlap.claim(&facts, item)
    }
}

/// Port of `dispatchBlocker`: why this item is not being dispatched at its current step, or
/// none when the only thing between it and a run is a free slot (EO-135).
pub fn dispatch_blocker(input: &EligibilityInput<'_>, item_id: &Value) -> JsResult<Option<Value>> {
    let wanted = Js::of(item_id);
    let mut item = None;
    for candidate in &input.items {
        if Js::of(candidate).get("id")?.strict_eq(&wanted) {
            item = Some(candidate);
            break;
        }
    }
    let Some(item) = item else {
        return Ok(Some(if input.paused {
            json!({ "kind": "paused" })
        } else {
            json!({ "kind": "unknown_step" })
        }));
    };
    let eligibility = Eligibility::new(input)?;
    if eligibility.held_by_pause(item)? {
        return Ok(Some(json!({ "kind": "paused" })));
    }
    eligibility.blocker_for(item)
}

/// Port of `dispatchBlockers`: every blocked item at once, leaving out what a pause holds.
pub fn dispatch_blockers(input: &EligibilityInput<'_>) -> JsResult<Vec<Blocked>> {
    let eligibility = Eligibility::new(input)?;
    let mut blocked = Vec::new();
    for item in &input.items {
        if eligibility.held_by_pause(item)? {
            continue;
        }
        if let Some(blocker) = eligibility.blocker_for(item)? {
            blocked.push(Blocked {
                item: item.clone(),
                blocker,
            });
        }
    }
    Ok(blocked)
}

/// Port of `hasDispatchableItem` (EO-577): whether any item waits for nothing but a slot.
pub fn has_dispatchable_item(input: &EligibilityInput<'_>) -> JsResult<bool> {
    let eligibility = Eligibility::new(input)?;
    for item in &input.items {
        if !eligibility.held_by_pause(item)? && eligibility.blocker_for(item)?.is_none() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Port of `tick`: the heart of EO. Given the same input, always the same dispatches in the
/// same order; the callbacks are asked what the TypeScript asked, in the order it asked.
pub fn tick(input: &TickInput<'_>) -> JsResult<Vec<Dispatch>> {
    let facts = &input.eligibility;
    let limits = input.limits;
    let mut eligibility = Eligibility::new(facts)?;

    let capacity_key_of = |item: &Value| -> JsResult<Value> {
        match &facts.capacity_key_of {
            Some(capacity_key_of) => capacity_key_of(item),
            None => Ok(Value::Null),
        }
    };

    let mut by_agent: HashMap<String, f64> = HashMap::new();
    let mut by_bucket: HashMap<String, f64> = HashMap::new();
    for run in &facts.active_runs {
        if !is_null(run, "agentId")? {
            *by_agent.entry(field_key(run, "agentId")?).or_insert(0.0) += 1.0;
        }
        let run_item = eligibility
            .lookups
            .item_by_id
            .get(&field_key(run, "itemId")?)
            .copied();
        let bucket = match run_item {
            Some(item) => capacity_key_of(item)?,
            None => Value::Null,
        };
        if !Js::of(&bucket).is_null() {
            *by_bucket.entry(key(&Js::of(&bucket))).or_insert(0.0) += 1.0;
        }
    }

    let first_in_line = input.first_in_line.as_ref();
    let mut ordered: Vec<&Value> = facts.items.iter().collect();
    eo_js::sort(&mut ordered, |a, b| {
        if let Some(first) = first_in_line {
            let a_first = first.has(&Js::of(a).get("id")?);
            if a_first != first.has(&Js::of(b).get("id")?) {
                return Ok(if a_first { -1.0 } else { 1.0 });
            }
        }
        let (ja, jb) = (Js::of(a), Js::of(b));
        let (pa, pb) = (ja.get("priority")?, jb.get("priority")?);
        if !pa.strict_eq(&pb) {
            return Ok(pb.to_number() - pa.to_number());
        }
        Ok(Js::of(a).get("createdAt")?.to_number() - Js::of(b).get("createdAt")?.to_number())
    })?;

    let mut remaining_by_agent: HashMap<String, f64> = HashMap::new();
    let mut remaining_by_bucket: HashMap<String, f64> = HashMap::new();
    let mut dispatches = Vec::new();
    let mut global_remaining = js_max(
        0.0,
        limits.global_concurrency
            - facts.active_runs.len() as f64
            - input.reserved_slots.unwrap_or(0.0),
    );

    for item in ordered {
        if eligibility.held_by_pause(item)? || eligibility.blocker_for(item)?.is_some() {
            continue;
        }
        let Some(step) = eligibility.lookups.step_for(item)? else {
            continue;
        };

        let kind = eligibility.step_agent_kind(step)?;
        let uncapped = !Js::of(&kind).is_null()
            && input
                .uncapped_roles
                .as_ref()
                .is_some_and(|roles| roles.has(&Js::of(&kind)));
        if !uncapped && global_remaining <= 0.0 {
            continue;
        }
        if !uncapped {
            let bucket = capacity_key_of(item)?;
            if !Js::of(&bucket).is_null() {
                let k = key(&Js::of(&bucket));
                let used = by_bucket.get(&k).copied().unwrap_or(0.0);
                let remaining = remaining_by_bucket
                    .get(&k)
                    .copied()
                    .unwrap_or(limits.per_repository_concurrency - used);
                if remaining <= 0.0 || remaining.is_nan() {
                    continue;
                }
            }
        }

        let mut consume_bucket = |item: &Value| -> JsResult<()> {
            let bucket = capacity_key_of(item)?;
            if Js::of(&bucket).is_null() {
                return Ok(());
            }
            let k = key(&Js::of(&bucket));
            let used = by_bucket.get(&k).copied().unwrap_or(0.0);
            let remaining = remaining_by_bucket
                .get(&k)
                .copied()
                .unwrap_or(limits.per_repository_concurrency - used);
            remaining_by_bucket.insert(k, remaining - 1.0);
            Ok(())
        };

        if is(step, "type", "builtin")? || is(step, "type", "module")? {
            if is_null(step, "entryAction")? {
                continue;
            }
            consume_bucket(item)?;
            dispatches.push(Dispatch {
                item: item.clone(),
                agent: None,
                action: field(step, "entryAction")?,
                step_id: field(step, "id")?,
            });
            eligibility.claim(item)?;
            global_remaining -= 1.0;
            continue;
        }

        let Some(agent) = eligibility.step_agent_of(step)? else {
            continue;
        };
        let agent_key = field_key(&agent, "id")?;
        let used = by_agent.get(&agent_key).copied().unwrap_or(0.0);
        let remaining = remaining_by_agent
            .get(&agent_key)
            .copied()
            .unwrap_or(limits.per_agent_concurrency - used);
        if !uncapped && (remaining <= 0.0 || remaining.is_nan()) {
            continue;
        }
        remaining_by_agent.insert(agent_key, remaining - 1.0);
        consume_bucket(item)?;
        let step_js = Js::of(step);
        let action = step_js.get("entryAction")?;
        dispatches.push(Dispatch {
            item: item.clone(),
            action: if action.is_nullish() {
                json!("")
            } else {
                action.to_value()
            },
            agent: Some(agent),
            step_id: field(step, "id")?,
        });
        eligibility.claim(item)?;
        global_remaining -= 1.0;
    }

    Ok(dispatches)
}
