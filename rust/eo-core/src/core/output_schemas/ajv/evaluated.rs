//! What ajv's `Ajv2019` and `Ajv2020` (`opts.unevaluated`) track of the properties and items a
//! schema has evaluated, for `unevaluatedProperties` and `unevaluatedItems` (W8 LF-4).
//!
//! ajv tracks them twice over: in its code generator, where `it.props` is `undefined`, a static
//! set of names, `true`, or a `Name` (a variable in the generated code), and in that variable at
//! run time. Which of the two a context holds turns on the order its keywords are compiled in,
//! not on the value read, and the two answer differently:
//!
//! - A static set is matched by `key !== "a"`, a variable by `props[key]`, which every name a
//!   plain object inherits (`constructor`, `toString`, …) passes.
//! - A variable is declared where the merge that made it is generated: a passing branch's
//!   (`anyOf`, `oneOf`, `then`, `else`) is declared inside that branch's `if (valid)`, so a
//!   branch that fails leaves it `undefined`, and the names merged into it before are lost.
//! - A merge into an `undefined` context takes the branch's own variable, whatever the branch
//!   came to: a failing branch's `patternProperties` names still count.
//! - `unevaluatedItems` compares the length with the variable: `undefined` never fails, and
//!   `true` is read as 1 (`must NOT have more than true items`).
//!
//! [`Scope::state`] is that tracking: the compiled shape, and, where the context was run, the
//! variable's value. What ajv would throw on or read past the end of (`patternProperties`
//! setting a name on a variable a failed branch left `undefined`, `unevaluatedItems` reading an
//! item at index `true`), and what is compiled into another function (a `$ref` ajv does not
//! inline, whose tracking crosses calls), is [`Hazard`]: the judge does not vouch for the
//! document, and whoever asked hands it on.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};

use super::{
    Dialect, Fault, OBJECT_PROTOTYPE, Pointed, Scope, always_valid, has_rules, has_rules_but_ref,
    js_keys, present, regex, schema_properties,
};

/// Why ajv's tracking is not followed here.
pub(super) type Hazard = &'static str;

/// The run-time value of ajv's `props` variable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    /// Never assigned: declared inside a block that did not run.
    Undefined,
    All,
    Some(BTreeSet<String>),
}

/// A variable ajv's generated code declares with `var` for what a context evaluated: the
/// context (its schema's address), what declared it there (the branch merged, the keyword, the
/// reference's target), and the inlined references the code was reached through
/// ([`Scope::var`]).
pub(super) type Var = (usize, usize, u64);

/// The variables' values where a pass of a loop's body ended: what a declaration the next pass
/// skips leaves in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Env {
    pub(super) props: HashMap<Var, Keys>,
    pub(super) items: HashMap<Var, Upto>,
}

impl Env {
    pub(super) fn extend(&mut self, from: &Env) {
        self.props
            .extend(from.props.iter().map(|(var, keys)| (*var, keys.clone())));
        self.items
            .extend(from.items.iter().map(|(var, upto)| (*var, *upto)));
    }
}

/// `it.props`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Props {
    Undefined,
    Static(BTreeSet<String>),
    All,
    Named(Keys),
    /// Merged from a function ajv compiles apart.
    Opaque,
}

/// The run-time value of ajv's `items` variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Upto {
    Undefined,
    All,
    To(usize),
}

/// `it.items`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Items {
    Undefined,
    Static(usize),
    All,
    Named(Upto),
    Opaque,
}

/// A context's `it.props` and `it.items`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Evaluated {
    pub(super) props: Props,
    pub(super) items: Items,
    /// `it.items` where the array's group ends, which is what `unevaluatedItems` (that group's
    /// last keyword) reads: an object's keywords come after it, and may merge items too.
    pub(super) items_read: Items,
    /// Where `patternProperties` ran with `it.props` a variable, that variable's value then:
    /// one left `undefined` by a failed branch is where ajv's `props[key] = true` throws.
    pub(super) pattern_props: Option<Keys>,
    /// Whether `patternProperties` met `it.props` as a variable here or in what merged into
    /// this context: under an `if`, compiled without `allErrors`, that is not followed.
    pub(super) patterns_named: bool,
    /// Whether `it.props` (`it.items`) is, or took names from, a variable ajv declared with
    /// `var` in a block that did not run, inside a loop that ran the block before in the same
    /// call of the function, where what the earlier pass left in it is not known here
    /// ([`Scope::carried_props`]).
    pub(super) carried_props: bool,
    pub(super) carried_items: bool,
    /// The context's schema's address.
    pub(super) at: usize,
    /// The variable `it.props` (`it.items`) is, where it is one.
    pub(super) props_var: Option<Var>,
    pub(super) items_var: Option<Var>,
    /// Each variable's value where the context's code ends, its own and its subschemas'.
    pub(super) finals: Env,
}

impl Default for Evaluated {
    fn default() -> Self {
        Self {
            props: Props::Undefined,
            items: Items::Undefined,
            items_read: Items::Undefined,
            pattern_props: None,
            patterns_named: false,
            carried_props: false,
            carried_items: false,
            at: 0,
            props_var: None,
            items_var: None,
            finals: Env::default(),
        }
    }
}

fn union(mut to: BTreeSet<String>, from: &BTreeSet<String>) -> BTreeSet<String> {
    to.extend(from.iter().cloned());
    to
}

/// A `props` variable's value once `to = to || {}` and `from`'s names are set on it.
fn set_on(to: Keys, from: &BTreeSet<String>) -> Keys {
    match to {
        Keys::All => Keys::All,
        Keys::Undefined => Keys::Some(from.clone()),
        Keys::Some(names) => Keys::Some(union(names, from)),
    }
}

/// `mergeEvaluated.props(gen, from, to, toName)`, its generated code run where `run`.
fn merge_props(to: Props, from: &Props, to_name: bool, run: bool) -> Props {
    let merged = match (to, from) {
        (_, Props::Opaque) | (Props::Opaque, _) => Props::Opaque,
        (Props::Undefined, from) => from.clone(),
        // `mergeNames`.
        (Props::Named(to), Props::Named(from)) => Props::Named(match (to, from) {
            (to, _) if !run => to,
            (to @ Keys::All, _) | (to, Keys::Undefined) => to,
            (_, Keys::All) => Keys::All,
            (to, Keys::Some(names)) => set_on(to, names),
        }),
        // `mergeToName` into `to`.
        (Props::Named(to), from) => Props::Named(match (to, from) {
            (to, _) if !run => to,
            (Keys::All, _) => Keys::All,
            (_, Props::All) => Keys::All,
            (to, Props::Static(names)) => set_on(to, names),
            (to, _) => to,
        }),
        // `mergeToName` into `from`, which is then the context's.
        (to, Props::Named(from)) => Props::Named(match (from.clone(), &to) {
            (from, _) if !run => from,
            (Keys::All, _) => Keys::All,
            (_, Props::All) => Keys::All,
            (from, Props::Static(names)) => set_on(from, names),
            (from, _) => from,
        }),
        // `mergeValues`.
        (_, Props::All) => Props::All,
        (Props::Static(to), Props::Static(from)) => Props::Static(union(to, from)),
        (to, Props::Static(_) | Props::Undefined) => to,
    };
    if !to_name {
        return merged;
    }
    // `resultToName`: a variable declared here, assigned only where this runs.
    match merged {
        Props::Named(_) | Props::Opaque => merged,
        _ if !run => Props::Named(Keys::Undefined),
        Props::Static(names) => Props::Named(Keys::Some(names)),
        Props::All => Props::Named(Keys::All),
        Props::Undefined => Props::Named(Keys::Undefined),
    }
}

/// JavaScript's `a > b ? a : b` on two `items` values, `undefined` comparing false.
fn larger(a: Upto, b: Upto) -> Upto {
    match (a, b) {
        (Upto::To(a), Upto::To(b)) if a > b => Upto::To(a),
        _ => b,
    }
}

fn upto(items: Items) -> Upto {
    match items {
        Items::Static(count) => Upto::To(count),
        Items::All => Upto::All,
        Items::Named(value) => value,
        Items::Undefined | Items::Opaque => Upto::Undefined,
    }
}

/// `mergeEvaluated.items(gen, from, to, toName)`, its generated code run where `run`.
fn merge_items(to: Items, from: Items, to_name: bool, run: bool) -> Items {
    let merged = match (to, from) {
        (_, Items::Opaque) | (Items::Opaque, _) => Items::Opaque,
        (Items::Undefined, from) => from,
        // `mergeNames`: `if (to !== true && from !== undefined) to = from === true ? true : …`.
        (Items::Named(to), Items::Named(from)) => Items::Named(match (to, from) {
            (to, _) if !run => to,
            (to @ Upto::All, _) | (to, Upto::Undefined) => to,
            (_, Upto::All) => Upto::All,
            (to, from) => larger(to, from),
        }),
        // `mergeToName` into `to`.
        (Items::Named(to), from) => Items::Named(match (to, upto(from)) {
            (to, _) if !run => to,
            (Upto::All, _) | (_, Upto::All) => Upto::All,
            (to, from) => larger(to, from),
        }),
        // `mergeToName` into `from`.
        (to, Items::Named(from)) => Items::Named(match (from, upto(to)) {
            (from, _) if !run => from,
            (Upto::All, _) | (_, Upto::All) => Upto::All,
            (from, to) => larger(from, to),
        }),
        // `mergeValues`.
        (_, Items::All) => Items::All,
        (Items::Static(to), Items::Static(from)) => Items::Static(to.max(from)),
        (to, _) => to,
    };
    if !to_name {
        return merged;
    }
    match merged {
        Items::Named(_) | Items::Opaque => merged,
        _ if !run => Items::Named(Upto::Undefined),
        other => Items::Named(upto(other)),
    }
}

impl Evaluated {
    /// `KeywordCxt.mergeEvaluated(schemaCxt, toName)`. Where `resultToName` declares a variable
    /// in a block that does not run, it holds what an earlier pass of a loop left in it.
    fn merge(&mut self, scope: &Scope<'_>, from: &Evaluated, to_name: bool, run: bool) {
        self.patterns_named |= from.patterns_named;
        self.finals.extend(&from.finals);
        if self.props != Props::All && from.props != Props::Undefined {
            let named = |props: &Props| matches!(props, Props::Named(_) | Props::Opaque);
            let (to, from_named) = (named(&self.props), named(&from.props));
            // A carried variable of `from`'s passes on where this context takes it as its own,
            // or copies from it.
            self.carried_props |= from.carried_props && (run || (!to && from_named));
            let before = std::mem::replace(&mut self.props, Props::Undefined);
            self.props = merge_props(before, &from.props, to_name, run);
            if !to && from_named {
                self.props_var = from.props_var;
            } else if !to && matches!(self.props, Props::Named(_)) {
                let var = scope.var(self.at, from.at);
                self.props_var = Some(var);
                if !run {
                    let (keys, known) = scope.carried_props(var);
                    self.props = Props::Named(keys);
                    self.carried_props |= !known;
                }
            }
        }
        if self.items != Items::All && from.items != Items::Undefined {
            let named = |items: Items| matches!(items, Items::Named(_) | Items::Opaque);
            let (to, from_named) = (named(self.items), named(from.items));
            self.carried_items |= from.carried_items && (run || (!to && from_named));
            self.items = merge_items(self.items, from.items, to_name, run);
            if !to && from_named {
                self.items_var = from.items_var;
            } else if !to && matches!(self.items, Items::Named(_)) {
                let var = scope.var(self.at, from.at);
                self.items_var = Some(var);
                if !run {
                    let (upto, known) = scope.carried_items(var);
                    self.items = Items::Named(upto);
                    self.carried_items |= !known;
                }
            }
        }
    }

    /// `KeywordCxt.mergeValidEvaluated(schemaCxt, valid)`: the merge inside `if (valid)`, and
    /// whether there was one.
    fn merge_valid(&mut self, scope: &Scope<'_>, from: &Evaluated, valid: bool) -> bool {
        self.patterns_named |= from.patterns_named;
        if self.props == Props::All && self.items == Items::All {
            self.finals.extend(&from.finals);
            return false;
        }
        self.merge(scope, from, true, valid);
        true
    }

    /// The context's own variables' values as its code ends.
    fn close_props(&mut self) {
        if let (Props::Named(keys), Some(var)) = (&self.props, self.props_var) {
            self.finals.props.insert(var, keys.clone());
        }
    }

    fn close_items(&mut self) {
        if let (Items::Named(upto), Some(var)) = (self.items, self.items_var) {
            self.finals.items.insert(var, upto);
        }
    }
}

/// `hasRef`: whether any object in `value` has a reference keyword (`inlineRef` refuses to
/// inline a schema that does).
pub(super) fn has_ref(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, child)| {
            matches!(
                key.as_str(),
                "$ref" | "$recursiveRef" | "$recursiveAnchor" | "$dynamicRef" | "$dynamicAnchor"
            ) || has_ref(child)
        }),
        Value::Array(values) => values.iter().any(has_ref),
        _ => false,
    }
}

impl Scope<'_> {
    /// Whether ajv tracks what is evaluated in this dialect (`opts.unevaluated`).
    pub(super) fn tracks(&self) -> bool {
        self.dialect != Dialect::Draft07
    }

    /// `schema`'s context once compiled, and, where `data` is the value it was run on, the
    /// variables' values after it ran (`None`: compiled, never run). `whole` false leaves out
    /// `unevaluatedProperties` and `unevaluatedItems` themselves: what they read.
    #[allow(clippy::too_many_lines)]
    pub(super) fn state(
        &self,
        doc: usize,
        schema: &Value,
        data: Option<&Value>,
        depth: usize,
        whole: bool,
    ) -> Result<Evaluated, Hazard> {
        if depth > 256 {
            return Err("references nested too deep to follow what is evaluated");
        }
        let d = self.dialect;
        let mut evaluated = Evaluated {
            at: std::ptr::from_ref(schema) as usize,
            ..Evaluated::default()
        };
        let _replaying = self.enter_state();
        let Value::Object(keywords) = schema else {
            return Ok(evaluated);
        };
        if !has_rules(d, keywords) {
            return Ok(evaluated);
        }
        let doc = match &self.ids {
            Some(ids) => ids.enter(doc, schema).unwrap_or(doc),
            None => doc,
        };
        let run = data.is_some();
        let valid = |schema: &Value| {
            data.is_some_and(|data| {
                self.sub(doc, schema, data, &mut Vec::new(), &mut Vec::new(), depth)
            })
        };
        if keywords.contains_key("$ref") && !has_rules_but_ref(d, keywords) {
            self.referenced(&mut evaluated, doc, schema, &keywords["$ref"], data, depth)?;
            evaluated.close_props();
            evaluated.close_items();
            return Ok(evaluated);
        }

        // The group for any value: a dynamic reference merges what its function evaluated,
        // read when it runs (`callRef` with no schema to read it from).
        if d != Dialect::Draft07
            && ["$dynamicRef", "$recursiveRef"]
                .iter()
                .any(|keyword| keywords.contains_key(*keyword))
        {
            if evaluated.props != Props::All {
                evaluated.props = Props::Opaque;
            }
            if evaluated.items != Items::All {
                evaluated.items = Items::Opaque;
            }
            // Without `allErrors`, the rest of the group does not run ([`Scope::dynamic_keywords`]).
            if self.strict.get() > 0
                && ["$ref", "anyOf", "oneOf", "allOf", "if", "not"]
                    .iter()
                    .any(|keyword| keywords.contains_key(*keyword))
            {
                return Err("a dynamic reference where ajv stops at the first failure");
            }
        }
        if let Some(reference) = keywords.get("$ref") {
            self.referenced(&mut evaluated, doc, schema, reference, data, depth)?;
        }
        if let Some(Value::Array(branches)) = keywords.get("anyOf") {
            // `validateUnion`: where nothing is merged, the branches after one that passes do
            // not run.
            let mut reached = run;
            let mut passed = false;
            for branch in branches {
                let state = self.state(doc, branch, data.filter(|_| reached), depth + 1, true)?;
                let holds = reached && valid(branch);
                passed |= holds;
                if !evaluated.merge_valid(self, &state, holds) {
                    reached = reached && !passed;
                }
            }
        }
        if let Some(Value::Array(branches)) = keywords.get("oneOf") {
            // The branches after a second that passes do not run, and that one merges nothing.
            let mut reached = run;
            let mut passed = false;
            for (index, branch) in branches.iter().enumerate() {
                if always_valid(d, branch) {
                    if reached && index > 0 && passed {
                        reached = false;
                    }
                    passed |= reached;
                    continue;
                }
                let state = self.state(doc, branch, data.filter(|_| reached), depth + 1, true)?;
                let holds = reached && valid(branch);
                let second = index > 0 && holds && passed;
                evaluated.merge(self, &state, true, holds && !second);
                if second {
                    reached = false;
                    passed = false;
                } else if holds {
                    passed = true;
                }
            }
        }
        if let Some(Value::Array(branches)) = keywords.get("allOf") {
            for branch in branches.iter().filter(|branch| !always_valid(d, branch)) {
                let state = self.state(doc, branch, data, depth + 1, true)?;
                evaluated.merge(self, &state, false, run);
            }
        }
        if let Some(condition) = keywords.get("if") {
            let clause = |name: &str| keywords.get(name).filter(|clause| !always_valid(d, clause));
            let (then, otherwise) = (clause("then"), clause("else"));
            if then.is_some() || otherwise.is_some() {
                let state = self.state(doc, condition, data, depth + 1, true)?;
                // ajv compiles `if` without `allErrors`: past its first failing keyword nothing
                // runs, a variable's merges with it, and that is not followed here.
                if state.patterns_named
                    || matches!(state.props, Props::Named(_) | Props::Opaque)
                    || matches!(state.items, Items::Named(_) | Items::Opaque)
                {
                    return Err("an if whose own tracking ajv runs without allErrors");
                }
                evaluated.merge(self, &state, false, run);
                let holds = valid(condition);
                for (clause, reached) in [(then, run && holds), (otherwise, run && !holds)] {
                    if let Some(clause) = clause {
                        let state =
                            self.state(doc, clause, data.filter(|_| reached), depth + 1, true)?;
                        evaluated.merge_valid(self, &state, reached && valid(clause));
                    }
                }
            }
        }

        // An array's group.
        let array = run && data.is_some_and(Value::is_array);
        let tuple = |evaluated: &mut Evaluated, schemas: &Value| {
            if let Value::Array(schemas) = schemas
                && !schemas.is_empty()
                && evaluated.items != Items::All
            {
                evaluated.items =
                    merge_items(evaluated.items, Items::Static(schemas.len()), false, array);
            }
        };
        if d == Dialect::Draft2020 {
            if let Some(prefix) = keywords.get("prefixItems") {
                tuple(&mut evaluated, prefix);
            }
            if keywords.contains_key("items") {
                evaluated.items = Items::All;
            }
        } else {
            if keywords.contains_key("additionalItems")
                && keywords.get("items").is_some_and(Value::is_array)
            {
                evaluated.items = Items::All;
            }
            match keywords.get("items") {
                Some(Value::Array(_)) => tuple(&mut evaluated, &keywords["items"]),
                Some(_) => evaluated.items = Items::All,
                None => {}
            }
        }
        if let Some(contains) = keywords.get("contains") {
            let min = keywords
                .get("minContains")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let max = keywords.get("maxContains").and_then(Value::as_f64);
            let ignored = max.is_none() && min == 0.0;
            let impossible = max.is_some_and(|max| min > max);
            if !ignored && !impossible && !always_valid(d, contains) {
                evaluated.items = Items::All;
            }
        }
        if let Some(rest) = keywords.get("unevaluatedItems") {
            if matches!(evaluated.items, Items::Opaque) {
                return Err("unevaluatedItems after a reference ajv compiles apart");
            }
            if matches!(evaluated.items, Items::Named(_))
                && rest.is_object()
                && !always_valid(d, rest)
            {
                return Err("unevaluatedItems as a schema where ajv may read an item at `true`");
            }
            evaluated.items_read = evaluated.items;
            evaluated.close_items();
            if whole {
                evaluated.items = Items::All;
            }
        }

        // An object's group.
        let object = run && data.is_some_and(Value::is_object);
        if keywords.contains_key("additionalProperties") {
            evaluated.props = Props::All;
        }
        // `validateSchemaDeps`: a dependent schema runs where its property is there, and merges
        // where it passes.
        let dependents = |evaluated: &mut Evaluated, entries: Vec<(&str, &Value)>| {
            for (name, dependent) in entries {
                if always_valid(d, dependent) {
                    continue;
                }
                let reached = object
                    && data
                        .and_then(Value::as_object)
                        .is_some_and(|fields| present(fields, name));
                let state =
                    self.state(doc, dependent, data.filter(|_| reached), depth + 1, true)?;
                evaluated.merge_valid(self, &state, reached && valid(dependent));
            }
            Ok::<(), Hazard>(())
        };
        if let Some(Value::Object(dependencies)) = keywords.get("dependencies") {
            let schemas = js_keys(dependencies)
                .into_iter()
                .filter(|key| *key != "__proto__" && !dependencies[*key].is_array())
                .map(|key| (key, &dependencies[key]))
                .collect();
            dependents(&mut evaluated, schemas)?;
        }
        let names: BTreeSet<String> = schema_properties(keywords.get("properties"))
            .into_iter()
            .map(str::to_owned)
            .collect();
        if !names.is_empty() && evaluated.props != Props::All {
            let to = std::mem::replace(&mut evaluated.props, Props::Undefined);
            evaluated.props = merge_props(to, &Props::Static(names), false, object);
        }
        let patterns = schema_properties(keywords.get("patternProperties"));
        let all_valid = patterns
            .iter()
            .all(|source| always_valid(d, &keywords["patternProperties"][*source]));
        if !patterns.is_empty() && !(all_valid && evaluated.props == Props::All) {
            // The own keys some pattern matches: each is set on the variable.
            let matched = || {
                let mut names = BTreeSet::new();
                if let Some(Value::Object(fields)) = data.filter(|_| object) {
                    for source in &patterns {
                        let Some(pattern) = regex(source) else {
                            continue;
                        };
                        names.extend(
                            js_keys(fields)
                                .into_iter()
                                .filter(|key| self.test(&pattern, key))
                                .map(str::to_owned),
                        );
                    }
                }
                names
            };
            match &evaluated.props {
                Props::Opaque => {
                    return Err("patternProperties after a reference ajv compiles apart");
                }
                Props::Named(keys) => {
                    let keys = keys.clone();
                    evaluated.pattern_props = Some(keys.clone());
                    evaluated.patterns_named = true;
                    // `props[key] = true`, which throws on `undefined` (`Scope::object` throws
                    // it where it runs) and does nothing on `true`.
                    let names = if object { matched() } else { BTreeSet::new() };
                    evaluated.props = Props::Named(match keys {
                        Keys::Some(_) if !names.is_empty() => set_on(keys, &names),
                        keys => keys,
                    });
                }
                Props::All => {}
                Props::Undefined | Props::Static(_) => {
                    let mut names = match &evaluated.props {
                        Props::Static(names) => names.clone(),
                        _ => BTreeSet::new(),
                    };
                    names.extend(matched());
                    // `evaluatedPropsToName`, in the object's group.
                    let pattern_properties = std::ptr::from_ref(&keywords["patternProperties"]);
                    let var = self.var(evaluated.at, pattern_properties as usize);
                    evaluated.props_var = Some(var);
                    evaluated.props = Props::Named(if object {
                        Keys::Some(names)
                    } else {
                        let (keys, known) = self.carried_props(var);
                        evaluated.carried_props |= !known;
                        keys
                    });
                }
            }
        }
        if let Some(Value::Object(dependencies)) = keywords.get("dependentSchemas") {
            let schemas = js_keys(dependencies)
                .into_iter()
                .map(|key| (key, &dependencies[key]))
                .collect();
            dependents(&mut evaluated, schemas)?;
        }
        evaluated.close_props();
        evaluated.close_items();
        if keywords.contains_key("unevaluatedProperties") {
            if matches!(evaluated.props, Props::Opaque) {
                return Err("unevaluatedProperties after a reference ajv compiles apart");
            }
            if whole {
                evaluated.props = Props::All;
            }
        }
        Ok(evaluated)
    }

    /// A `$ref`'s merge: an inlined target's context merged as it is compiled; one ajv compiles
    /// into a function of its own (a target with a reference in it) merged as `callRef` reads
    /// it, from what the function's compile left where that had ended and from what the call
    /// left where it had not. Where ids are registered, or the target is a meta-schema's or
    /// asynchronous, that is not followed.
    #[allow(clippy::too_many_arguments)]
    fn referenced(
        &self,
        evaluated: &mut Evaluated,
        doc: usize,
        site: &Value,
        reference: &Value,
        data: Option<&Value>,
        depth: usize,
    ) -> Result<(), Hazard> {
        let Some(reference) = reference.as_str() else {
            return Ok(());
        };
        let opaque = |evaluated: &mut Evaluated| {
            if evaluated.props != Props::All {
                evaluated.props = Props::Opaque;
            }
            if evaluated.items != Items::All {
                evaluated.items = Items::Opaque;
            }
        };
        let (target, schema) = match self.resolve(doc, reference) {
            Pointed::Found(target, schema) => (target, schema),
            // A meta-schema's function, or a document whose ids this does not compile, apart.
            // A schema in a meta-schema nothing below which reads `dynamicAnchors` or a base
            // (`MetaTarget::Pointer`): inlined where it holds no `$ref` (`inlineOrCompile`), its
            // function's `evaluated` read where it does. Either is followed where what it
            // evaluated is fixed when it is compiled.
            Pointed::MetaPointer(index, target) => {
                let meta = Scope::meta_at(self.dialect, index);
                let inline = !has_ref(target);
                let state = meta.state(0, target, None, depth + 1, true)?;
                let fixed = matches!(
                    state.props,
                    Props::Undefined | Props::Static(_) | Props::All
                ) && matches!(
                    state.items,
                    Items::Undefined | Items::Static(_) | Items::All
                );
                if !fixed {
                    opaque(evaluated);
                    return Ok(());
                }
                let from = Evaluated {
                    props: state.props,
                    items: state.items,
                    ..Evaluated::default()
                };
                let run = if inline {
                    data.is_some()
                } else {
                    // `addEvaluatedFrom` merges only where the call passed.
                    data.is_some_and(|data| {
                        meta.sub(0, target, data, &mut Vec::new(), &mut Vec::new(), depth)
                    })
                };
                evaluated.merge(self, &from, false, run);
                return Ok(());
            }
            Pointed::Meta(_) => {
                opaque(evaluated);
                return Ok(());
            }
            Pointed::Missing | Pointed::Unread => return Ok(()),
        };
        let followed = if reference == "#" || reference == "#/" {
            Ok((target, schema))
        } else {
            self.followed(target, schema)
        };
        let Ok((target, schema)) = followed else {
            opaque(evaluated);
            return Ok(());
        };
        if !has_ref(schema) {
            // Inlined (`inlineRef`): merged as any subschema is.
            let state = self.inlined(site, || self.state(target, schema, data, depth + 1, true))?;
            evaluated.merge(self, &state, false, data.is_some());
            return Ok(());
        }
        // `callRef`, `addEvaluatedFrom` merging only where the call passed.
        let asynchronous = schema.get("$async").is_some_and(super::ids::truthy);
        let Some(recursive) = self.recursive_site(site).filter(|_| !asynchronous) else {
            opaque(evaluated);
            return Ok(());
        };
        let callee = match data {
            Some(_) => {
                Some(self.in_function(|| self.state(target, schema, data, depth + 1, true))?)
            }
            None => None,
        };
        let passed = data.is_some_and(|data| {
            self.in_function(|| {
                self.sub(
                    target,
                    schema,
                    data,
                    &mut Vec::new(),
                    &mut Vec::new(),
                    depth,
                )
            })
        });
        // What ajv read when it compiled the call: `sch.validate.evaluated`, which a function
        // still being compiled has none of.
        let compiled = if recursive {
            None
        } else {
            Some(self.in_function(|| self.state(target, schema, None, depth + 1, true))?)
        };
        // The variable `callRef` declares in the block a failed call, or one not made, skips.
        let var = self.var(
            std::ptr::from_ref(site) as usize,
            std::ptr::from_ref(schema) as usize,
        );
        let mut from = Evaluated {
            props_var: Some(var),
            items_var: Some(var),
            ..Evaluated::default()
        };
        match compiled.as_ref().map(|compiled| &compiled.props) {
            Some(Props::Opaque) => from.props = Props::Opaque,
            Some(props @ (Props::Undefined | Props::Static(_) | Props::All)) => {
                from.props = props.clone();
            }
            // `gen.var("props", `${source}.evaluated.props`)`, read when the call returns.
            Some(Props::Named(_)) | None => {
                from.props = match callee.as_ref().map(|callee| &callee.props) {
                    Some(Props::Opaque) => Props::Opaque,
                    // The object the function was compiled with, which the caller would go on
                    // to set its own names on, for every later call to read.
                    Some(Props::Static(_)) => Props::Opaque,
                    Some(Props::Named(keys)) if passed => Props::Named(keys.clone()),
                    Some(Props::All) if passed => Props::Named(Keys::All),
                    _ if passed => Props::Named(Keys::Undefined),
                    _ => {
                        let (keys, known) = self.carried_props(var);
                        from.carried_props = !known;
                        Props::Named(keys)
                    }
                };
            }
        }
        match compiled.as_ref().map(|compiled| compiled.items) {
            Some(Items::Named(_)) | None => {
                from.items = match callee.as_ref().map(|callee| callee.items) {
                    Some(Items::Opaque) => Items::Opaque,
                    Some(items) if passed => Items::Named(upto(items)),
                    _ => {
                        let (upto, known) = self.carried_items(var);
                        from.carried_items = !known;
                        Items::Named(upto)
                    }
                };
            }
            Some(items) => from.items = items,
        }
        evaluated.merge(self, &from, false, passed);
        Ok(())
    }

    /// `unevaluatedItems` on an array, what came before it in its context being `evaluated`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn unevaluated_items(
        &self,
        doc: usize,
        rest: &Value,
        items: &[Value],
        evaluated: Items,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        // `const items = it.items || 0`, then the length compared with it.
        let (from, shown): (Option<usize>, String) = match evaluated {
            Items::All | Items::Opaque => return,
            Items::Undefined => (Some(0), "0".into()),
            Items::Static(count) | Items::Named(Upto::To(count)) => {
                (Some(count), count.to_string())
            }
            // `len > true` is `len > 1`.
            Items::Named(Upto::All) => (Some(1), "true".into()),
            // `len > undefined` is false.
            Items::Named(Upto::Undefined) => (None, "undefined".into()),
        };
        let Some(from) = from else {
            return;
        };
        if items.len() <= from {
            return;
        }
        if rest == &Value::Bool(false) {
            self.fault(path, out, format!("must NOT have more than {shown} items"));
        } else if rest.is_object() && !always_valid(self.dialect, rest) {
            let mut pass = super::Loop::default();
            let start = out.len();
            for (index, item) in items.iter().enumerate().skip(from) {
                if self.stops(out, start) {
                    break;
                }
                let part = index.to_string();
                self.looped(&mut pass, doc, rest, item, &part, path, out, depth);
            }
        }
    }

    /// `unevaluatedProperties` on an object, what came before it in its context being
    /// `evaluated`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn unevaluated_properties(
        &self,
        doc: usize,
        rest: &Value,
        fields: &Map<String, Value>,
        evaluated: &Props,
        path: &mut Vec<String>,
        out: &mut Vec<Fault>,
        depth: usize,
    ) {
        let unevaluated = |key: &str| match evaluated {
            Props::All | Props::Opaque | Props::Named(Keys::All) => false,
            Props::Undefined | Props::Named(Keys::Undefined) => true,
            Props::Static(names) => !names.contains(key),
            // `props[key]`: what a plain object inherits is there.
            Props::Named(Keys::Some(names)) => {
                !names.contains(key) && !OBJECT_PROTOTYPE.contains(&key)
            }
        };
        let mut pass = super::Loop::default();
        let start = out.len();
        for key in js_keys(fields) {
            if self.stops(out, start) {
                break;
            }
            if !unevaluated(key) {
                continue;
            }
            if rest == &Value::Bool(false) {
                self.fault(path, out, "must NOT have unevaluated properties");
            } else if rest.is_object() && !always_valid(self.dialect, rest) {
                self.looped(&mut pass, doc, rest, &fields[key], key, path, out, depth);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn merges_as_ajvs_generated_code_does() {
        // A passing branch's names, merged into nothing, become a variable.
        assert_eq!(
            merge_props(Props::Undefined, &Props::Static(names(&["a"])), true, true),
            Props::Named(Keys::Some(names(&["a"])))
        );
        // …declared where the branch passed: where it did not, never assigned.
        assert_eq!(
            merge_props(
                Props::Static(names(&["a"])),
                &Props::Static(names(&["b"])),
                true,
                false
            ),
            Props::Named(Keys::Undefined)
        );
        assert_eq!(
            merge_props(
                Props::Static(names(&["a"])),
                &Props::Static(names(&["b"])),
                true,
                true
            ),
            Props::Named(Keys::Some(names(&["a", "b"])))
        );
        // `to = to || {}` brings an unassigned variable back.
        assert_eq!(
            merge_props(
                Props::Named(Keys::Undefined),
                &Props::Static(names(&["c"])),
                false,
                true
            ),
            Props::Named(Keys::Some(names(&["c"])))
        );
        assert_eq!(
            merge_items(Items::Undefined, Items::All, true, true),
            Items::Named(Upto::All)
        );
        assert_eq!(
            merge_items(Items::Static(1), Items::All, true, true),
            Items::Named(Upto::All)
        );
        assert_eq!(
            merge_items(Items::Named(Upto::Undefined), Items::Static(2), false, true),
            Items::Named(Upto::To(2))
        );
    }

    #[test]
    fn a_reference_with_a_reference_in_it_is_compiled_apart() {
        assert!(has_ref(&serde_json::json!({ "items": [{ "$ref": "#" }] })));
        assert!(has_ref(
            &serde_json::json!({ "enum": [{ "$dynamicAnchor": "x" }] })
        ));
        assert!(!has_ref(
            &serde_json::json!({ "properties": { "ref": { "type": "string" } } })
        ));
    }
}
