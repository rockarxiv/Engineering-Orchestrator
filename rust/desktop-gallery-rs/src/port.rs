//! The Rust port of `apps/desktop/src/main/gallery/`: the first item's brief and the "Use
//! this" form (`firstItemBrief.ts`, `form.ts`).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `documentBoards`/`documentSteps`
//! and `moduleInputProblems` from `@eo/core` are the ports in `rust/core-schemas-*-rs`.
//!
//! Not ported, and kept in TypeScript at the bridge: `rememberListed`, `listedTemplate` and
//! `listedByToken` (`session.ts`) hold module-level state that `forgetListed` clears from
//! TypeScript and hand back the very object they were given; `opensPullRequests` and
//! `forgeCardNeed` read the process's installed `registry`, which `useRegistry` sets and no
//! argument carries.

#![forbid(unsafe_code)]

/// `documentBoards`/`documentSteps`, as `rust/core-schemas-pipelineexport-rs` ports them.
#[path = "../../core-schemas-pipelineexport-rs/src/port.rs"]
pub mod pipeline_export;

/// `moduleInputProblems`, as `rust/core-schemas-modules-rs` ports it.
#[path = "../../core-schemas-modules-rs/src/port.rs"]
pub mod modules;

use eo_js::{Js, Kind, gt, is_js_whitespace, sort};
use serde_json::{Map, Value, json};

/// What every object inherits from `Object.prototype`, as a property read finds it.
/// (Copied from `rust/core-schemas-modules-rs`.)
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

/// `RUNTIMES` (`runtimes/catalog.ts`): each runtime's id and the label a person sees.
const RUNTIMES: [(&str, &str); 2] = [("claude", "Claude Code"), ("codex", "Codex")];

/// `${value}` in a template literal.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// A key JS orders before the others: an array index, ascending.
/// (Copied from `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object, in JS property order.
/// (Copied from `rust/core-itemextensions-rs`.)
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

fn unit_value(unit: u16) -> Value {
    String::from_utf16(&[unit]).map_or_else(|_| json!({ "$utf16": [unit] }), Value::String)
}

/// `Object.entries(value)`. (Copied from `rust/core-schemas-modules-rs`.)
fn entries(value: &Js<'_>) -> Result<Vec<(String, Value)>, String> {
    let mut ordered = Map::new();
    match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(&mut ordered, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(&mut ordered, i.to_string(), v.clone())),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .for_each(|(i, unit)| define(&mut ordered, i.to_string(), unit_value(*unit))),
        Kind::Bool(_) | Kind::Number(_) => {}
    }
    Ok(ordered.into_iter().collect())
}

/// `obj[key]` for a string key: a string's code unit by index, and what an object inherits
/// (a function, so `None` tells the caller it is not a string).
fn prop<'v>(obj: &'v Js<'_>, key: &str) -> Result<Option<Js<'v>>, String> {
    match obj.kind() {
        Kind::String(u) => {
            if let Some(unit) = array_index(key).and_then(|i| u.get(i as usize)) {
                return Ok(Some(Js::owned(unit_value(*unit))));
            }
        }
        Kind::Object(o) if !o.contains_key(key) && OBJECT_PROTOTYPE.contains(&key) => {
            return Ok(None);
        }
        _ => {}
    }
    obj.get(key).map(Some)
}

/// A `Set`/`Map` marker's elements. (Copied from `rust/core-itemtypeauthoring-rs`.)
fn collection<'v>(value: &Js<'v>) -> Option<&'v [Value]> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let (tag, items) = o.iter().next()?;
    (tag == "$set" || tag == "$map").then_some(items.as_array()?.as_slice())
}

/// `for (const each of value)` and `[...value]`: arrays, a `Set`'s elements, a `Map`'s
/// pairs, a string's code points. (Copied from `rust/core-itemtypeauthoring-rs`.)
fn iterate(value: &Js<'_>, name: &str) -> Result<Vec<Value>, String> {
    if let Some(items) = collection(value) {
        return Ok(items.to_vec());
    }
    match value.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(u) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                )
            })
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// `value.trim()`: the trimmed string, or the throw JS gives.
fn trim(value: &Js<'_>, name: &str) -> Result<String, String> {
    match value.as_string() {
        Some(s) => Ok(s.trim_matches(is_js_whitespace).to_owned()),
        None => {
            value.get("trim")?;
            Err(format!("TypeError: {name}.trim is not a function"))
        }
    }
}

/// `list.join(separator)`.
fn join(list: &Js<'_>, name: &str, separator: &str) -> Result<String, String> {
    match list.kind() {
        Kind::Array(a) => Ok(a
            .iter()
            .map(|v| {
                let v = Js::of(v);
                if v.is_nullish() {
                    String::new()
                } else {
                    tpl(&v)
                }
            })
            .collect::<Vec<_>>()
            .join(separator)),
        _ => {
            list.get("join")?;
            Err(format!("TypeError: {name}.join is not a function"))
        }
    }
}

/// `a ?? b`.
fn or_else<'v>(a: Js<'v>, b: impl FnOnce() -> Result<Js<'v>, String>) -> Result<Js<'v>, String> {
    if a.is_nullish() { b() } else { Ok(a) }
}

fn as_list(value: Value) -> Result<Vec<Value>, String> {
    match value {
        Value::Array(a) => Ok(a),
        _ => Err("TypeError: documentSteps returned no list".into()),
    }
}

/// Port of `firstItemBrief` (`apps/desktop/src/main/gallery/firstItemBrief.ts:21`).
pub fn first_item_brief(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let template = input.destructure("template")?;
    let project = input.destructure("project")?;
    let pipeline = input.destructure("pipeline")?;
    let question = opening_question(&template)?;
    let project_name = tpl(&project.get("name")?);
    let project_line = format!(
        "- Project: {} (id: {})",
        tpl(&project.get("name")?),
        tpl(&project.get("id")?)
    );
    let pipeline_line = format!(
        "- Pipeline: {} (id: {}), set up just now from the template \"{}\"",
        tpl(&pipeline.get("name")?),
        tpl(&pipeline.get("id")?),
        tpl(&template.get("title")?)
    );
    let ask = format!(
        "Ask whatever else you need to know, then propose that first piece of work with `pipeline` set to \"{}\". Nothing is filed until they approve it.",
        tpl(&pipeline.get("name")?)
    );
    Ok([
        format!("Help the person file the first piece of work for {project_name}."),
        String::new(),
        project_line,
        pipeline_line,
        String::new(),
        "Open by asking them this, in your own words if they read better, and nothing else yet:"
            .into(),
        String::new(),
        format!("> {question}"),
        String::new(),
        ask,
    ]
    .join("\n"))
}

fn opening_question(template: &Js<'_>) -> Result<String, String> {
    let own = template.get("openingQuestion")?;
    let own = if own.is_nullish() {
        String::new()
    } else {
        trim(&own, "template.openingQuestion?")?
    };
    if !own.is_empty() {
        return Ok(own);
    }
    let title = tpl(&template.get("title")?);
    let description = trim(&template.get("description")?, "template.description")?;
    Ok(format!(
        "{title}: {description} What is the first piece of work you want it to take on?"
    ))
}

/// Port of `openingQuestionOf` (`apps/desktop/src/main/gallery/firstItemBrief.ts:44`).
pub fn opening_question_of(template: Value) -> Result<String, String> {
    opening_question(&Js::of(&template))
}

/// `document.modules.find((candidate) => candidate.slug === slug)`.
fn module_for(document: &Js<'_>, slug: &Js<'_>) -> Result<Option<Value>, String> {
    let modules = document.get("modules")?;
    let found = modules.find("document.modules", |candidate| {
        Ok(candidate.get("slug")?.strict_eq(slug))
    })?;
    Ok(found.cloned())
}

fn blanks_of(document: &Value) -> Result<Vec<Value>, String> {
    let doc = Js::of(document);
    let mut blanks = Vec::new();
    for step in as_list(pipeline_export::document_steps(document.clone())?)? {
        let step = Js::of(&step);
        if !step.get("type")?.is_str("module") || step.get("entryAction")?.is_null() {
            continue;
        }
        let Some(module) = module_for(&doc, &step.get("entryAction")?)? else {
            continue;
        };
        let module = Js::of(&module);
        for (name, input) in entries(&module.get("manifest")?.get("inputs")?)? {
            let input = Js::of(&input);
            let id = tpl(&step.get("id")?);
            let label = format!("{} · {name}", tpl(&step.get("name")?));
            let help = or_else(input.get("description")?, || Ok(Js::owned(json!(""))))?;
            let default = input.get("default")?;
            let unset = default.is_nullish();
            blanks.push(json!({
                "key": format!("{id}.{name}"),
                "kind": "stepInput",
                "label": label,
                "help": help.to_value(),
                "required": unset,
                "default": if unset { String::new() } else { tpl(&default) },
                "valueType": input.get("type")?.to_value(),
                "connector": null,
            }));
        }
    }

    let template = doc.get("template")?;
    let own = if template.is_nullish() {
        Js::UNDEFINED
    } else {
        template.get("blanks")?
    };
    let own = or_else(own, || Ok(Js::owned(json!([]))))?;
    for blank in iterate(&own, "document.template?.blanks ?? []")? {
        let blank = Js::of(&blank);
        let field = |key: &str| Ok::<Value, String>(blank.get(key)?.to_value());
        blanks.push(json!({
            "key": field("key")?,
            "kind": field("kind")?,
            "label": field("label")?,
            "help": field("help")?,
            "required": field("required")?,
            "default": field("default")?,
            "valueType": "string",
            "connector": field("connector")?,
        }));
    }

    if wants_repository_of(document)? {
        let taken: Vec<Value> = blanks.iter().map(|b| b["key"].clone()).collect();
        blanks.push(json!({
            "key": unused_key("repository", &taken),
            "kind": "repository",
            "label": "Repository",
            "help": "The git checkout its work happens in. More can be added once the project is made.",
            "required": false,
            "default": "",
            "valueType": "string",
            "connector": null,
        }));
    }
    Ok(blanks)
}

/// Port of `galleryBlanks` (`apps/desktop/src/main/gallery/form.ts:120`).
pub fn gallery_blanks(document: Value) -> Result<Vec<Value>, String> {
    blanks_of(&document)
}

/// `unusedKey`: a key none of the pack's own blanks has.
fn unused_key(wanted: &str, taken: &[Value]) -> String {
    let mut key = wanted.to_owned();
    let mut n = 2;
    while taken.iter().any(|t| Js::of(t).is_str(&key)) {
        key = format!("{wanted}-{n}");
        n += 1;
    }
    key
}

/// Port of `repositoryAnswer` (`apps/desktop/src/main/gallery/form.ts:204`).
pub fn repository_answer(document: Value, answers: Value) -> Result<String, String> {
    let blanks = blanks_of(&document)?;
    let blank = blanks
        .iter()
        .find(|candidate| Js::of(&candidate["kind"]).is_str("repository"));
    let Some(blank) = blank else {
        return Ok(String::new());
    };
    let answers = Js::of(&answers);
    let key = Js::of(&blank["key"]).to_js_string();
    let answer = match prop(&answers, &key)? {
        Some(answer) => or_else(answer, || Ok(Js::owned(json!(""))))?,
        None => {
            return Err("TypeError: (answers[blank.key] ?? \"\").trim is not a function".into());
        }
    };
    trim(&answer, "(answers[blank.key] ?? \"\")")
}

fn wants_repository_of(document: &Value) -> Result<bool, String> {
    let doc = Js::of(document);
    let template = doc.get("template")?;
    let own = if template.is_nullish() {
        Js::UNDEFINED
    } else {
        template.get("blanks")?
    };
    let own = or_else(own, || Ok(Js::owned(json!([]))))?;
    if own.some("(document.template?.blanks ?? [])", |blank| {
        Ok(blank.get("kind")?.is_str("folder"))
    })? {
        return Ok(false);
    }
    let steps = pipeline_export::document_steps(document.clone())?;
    Js::of(&steps).some("documentSteps(document)", |step| {
        Ok(step.get("type")?.is_str("builtin"))
    })
}

/// Port of `wantsRepository` (`apps/desktop/src/main/gallery/form.ts:227`).
pub fn wants_repository(document: Value) -> Result<bool, String> {
    wants_repository_of(&document)
}

/// Steps in pipeline order: `[...steps].sort((left, right) => left.position - right.position)`.
fn by_position(mut steps: Vec<Value>) -> Result<Vec<Value>, String> {
    sort(&mut steps, |left, right| {
        Ok(Js::of(left).get("position")?.to_number() - Js::of(right).get("position")?.to_number())
    })?;
    Ok(steps)
}

/// Port of `gallerySteps` (`apps/desktop/src/main/gallery/form.ts:266`).
pub fn gallery_steps(document: Value) -> Result<Vec<Value>, String> {
    let document = Js::of(&document);
    let steps = document.get("steps")?;
    by_position(iterate(&steps, "document.steps")?)?
        .iter()
        .map(|step| {
            let step = Js::of(step);
            Ok(json!({
                "id": step.get("id")?.to_value(),
                "name": step.get("name")?.to_value(),
                "type": step.get("type")?.to_value(),
                "isTerminal": step.get("isTerminal")?.to_value(),
            }))
        })
        .collect()
}

/// Port of `galleryRoleSlots` (`apps/desktop/src/main/gallery/form.ts:273`).
pub fn gallery_role_slots(document: Value) -> Result<Vec<Value>, String> {
    let mut slots = Vec::new();
    for board in pipeline_export::document_boards(document)? {
        let board = Js::of(&board);
        let steps = board.get("steps")?;
        let mut deciding = Vec::new();
        for step in iterate(&steps, "board.steps")? {
            let s = Js::of(&step);
            if s.get("type")?.is_str("user")
                && !s.get("isTerminal")?.truthy()
                && gt(&s.get("results")?.get("length")?, &Js::owned(json!(0)))
            {
                deciding.push(step);
            }
        }
        for step in by_position(deciding)? {
            let step = Js::of(&step);
            slots.push(json!({
                "stepId": step.get("id")?.to_value(),
                "name": step.get("name")?.to_value(),
            }));
        }
    }
    Ok(slots)
}

/// `agentNameFor` (`modules/pipelineTransfer.ts`): the role by the name its agent is given.
fn agent_name_for(slug: &Js<'_>) -> Result<String, String> {
    let Some(text) = slug.as_string() else {
        slug.get("replace")?;
        return Err("TypeError: slug.replace is not a function".into());
    };
    // `slug.replace(/[_-]+/g, " ")`
    let mut words = String::with_capacity(text.len());
    let mut run = false;
    for c in text.chars() {
        let dash = c == '_' || c == '-';
        if dash && !run {
            words.push(' ');
        } else if !dash {
            words.push(c);
        }
        run = dash;
    }
    let words = words.trim_matches(is_js_whitespace);
    let Some(first) = words.chars().next() else {
        return Ok(text);
    };
    // `words[0]` is one UTF-16 code unit: half of a pair is left as it is.
    let upper: String = if first.len_utf16() == 1 {
        first.to_uppercase().collect()
    } else {
        first.to_string()
    };
    Ok(format!("{upper}{}", &words[first.len_utf8()..]))
}

/// `runtimeName`, on any value: the label, `undefined` for what `Object.prototype` has, or the
/// id itself.
fn runtime_name_of(id: &Js<'_>) -> Value {
    let key = id.to_js_string();
    if let Some((_, label)) = RUNTIMES.iter().find(|(runtime, _)| *runtime == key) {
        return json!(label);
    }
    if OBJECT_PROTOTYPE.contains(&key.as_str()) {
        return eo_js::undefined_value();
    }
    id.to_value()
}

/// `signedIn.includes(value)`: SameValueZero over an array, a substring for a string.
fn includes(list: &Js<'_>, value: &Js<'_>) -> Result<bool, String> {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    match list.kind() {
        Kind::Array(a) => Ok(a
            .iter()
            .map(Js::of)
            .any(|v| v.strict_eq(value) || (nan(&v) && nan(value)))),
        Kind::String(_) => Ok(list.to_js_string().contains(&value.to_js_string())),
        _ => {
            list.get("includes")?;
            Err("TypeError: signedIn.includes is not a function".into())
        }
    }
}

/// `signedIn[0]`.
fn first_of(list: &Js<'_>) -> Result<Value, String> {
    Ok(match prop(list, "0")? {
        Some(first) => first.to_value(),
        None => eo_js::undefined_value(),
    })
}

fn role_need(slot: &Js<'_>, signed_in: &Js<'_>) -> Result<Value, String> {
    let backend = slot.get("recommendedBackend")?;
    let usable = if !backend.is_null() && includes(signed_in, &backend)? {
        backend.clone()
    } else {
        or_else(Js::owned(first_of(signed_in)?), || {
            Ok(Js::owned(Value::Null))
        })?
    };
    let role = agent_name_for(&slot.get("slug")?)?;
    let key = format!("role:{}", tpl(&slot.get("slug")?));
    let filled = slot.get("filled")?;
    let named = |v: &Js<'_>| tpl(&Js::owned(runtime_name_of(v)));
    let why = if filled.truthy() {
        Value::Null
    } else if usable.is_null() {
        json!(if backend.is_null() {
            format!(
                "Nothing on this machine is signed in, so the {role} steps have no agent to run on yet."
            )
        } else {
            format!(
                "The {role} steps were set up to run on {}, and nothing on this machine is signed in to it.",
                named(&backend)
            )
        })
    } else {
        json!(format!("The {role} steps have no agent to run on yet."))
    };
    let fix = if filled.truthy() {
        Value::Null
    } else if usable.is_null() {
        let label = if backend.is_null() {
            "Sign in".to_owned()
        } else {
            format!("Sign in to {}", named(&backend))
        };
        json!({ "kind": "backend", "label": label, "target": backend.to_value() })
    } else {
        json!({
            "kind": "role",
            "label": format!("Use {} for these steps", named(&usable)),
            "target": slot.get("slug")?.to_value(),
        })
    };
    Ok(json!({
        "key": key,
        "line": format!("An agent for the {role} steps"),
        "met": filled.to_value(),
        "why": why,
        "fix": fix,
    }))
}

/// Port of `galleryNeeds` (`apps/desktop/src/main/gallery/form.ts:300`).
pub fn gallery_needs(
    preflight: Value,
    extra: Value,
    signed_in: Value,
) -> Result<Vec<Value>, String> {
    let preflight = Js::of(&preflight);
    let default = |v: Value| {
        if Js::of(&v).is_undefined() {
            json!([])
        } else {
            v
        }
    };
    let extra = default(extra);
    let signed_in = default(signed_in);
    let signed_in = Js::of(&signed_in);
    let mut needs = Vec::new();

    for slot in iterate(&preflight.get("roleSlots")?, "preflight.roleSlots")? {
        needs.push(role_need(&Js::of(&slot), &signed_in)?);
    }

    for connector in iterate(&preflight.get("connectors")?, "preflight.connectors")? {
        let connector = Js::of(&connector);
        let label = tpl(&connector.get("label")?);
        let line = format!("{label} — {}", tpl(&connector.get("description")?));
        let connected = connector.get("connected")?;
        let why = if connected.truthy() {
            Value::Null
        } else {
            json!(format!(
                "Nothing on this machine is signed in to {} yet, so anything sent through it would go nowhere.",
                tpl(&connector.get("label")?)
            ))
        };
        let fix = if connected.truthy() || connector.get("server")?.is_null() {
            Value::Null
        } else {
            json!({
                "kind": "connector",
                "label": format!("Connect {}", tpl(&connector.get("label")?)),
                "target": connector.get("server")?.to_value(),
            })
        };
        needs.push(json!({
            "key": format!("connector:{}", tpl(&connector.get("slug")?)),
            "line": line,
            "met": connected.to_value(),
            "why": why,
            "fix": fix,
        }));
    }

    for secret in iterate(
        &preflight.get("missingSecrets")?,
        "preflight.missingSecrets",
    )? {
        let secret = Js::of(&secret);
        let key = format!("secret:{}", tpl(&secret.get("name")?));
        let line = format!(
            "{}, for {}",
            tpl(&secret.get("name")?),
            join(&secret.get("wantedBy")?, "secret.wantedBy", ", ")?
        );
        let why = format!(
            "EO has no value for {} on this machine, so {} would run without it.",
            tpl(&secret.get("name")?),
            join(&secret.get("wantedBy")?, "secret.wantedBy", ", ")?
        );
        needs.push(json!({
            "key": key,
            "line": line,
            "met": false,
            "why": why,
            "fix": { "kind": "secret", "label": "Set it", "target": secret.get("name")?.to_value() },
        }));
    }

    for binary in iterate(
        &preflight.get("missingBinaries")?,
        "preflight.missingBinaries",
    )? {
        let binary = Js::of(&binary);
        let key = format!("binary:{}", tpl(&binary.get("name")?));
        let line = format!(
            "{} on your PATH, for {}",
            tpl(&binary.get("name")?),
            join(&binary.get("wantedBy")?, "binary.wantedBy", ", ")?
        );
        let why = format!(
            "No directory on this machine's PATH provides {}. Install it, then come back to this line.",
            tpl(&binary.get("name")?)
        );
        needs.push(json!({ "key": key, "line": line, "met": false, "why": why, "fix": null }));
    }

    let count = preflight.get("moduleCount")?;
    if gt(&count, &Js::owned(json!(0))) {
        let plural = if count.strict_eq(&Js::owned(json!(1))) {
            ""
        } else {
            "s"
        };
        needs.push(json!({
            "key": "modules",
            "line": format!("{} module{plural} to read and approve", tpl(&preflight.get("moduleCount")?)),
            "met": false,
            "why": "A module is code from somebody else's machine. EO runs none of it until you have read it and approved it.",
            "fix": null,
        }));
    }

    needs.extend(iterate(&Js::of(&extra), "extra")?);
    Ok(needs)
}

/// `parseInputValue`: one typed value out of what somebody typed, or null.
fn parse_input_value(written: &str, kind: &Js<'_>) -> Value {
    if kind.is_str("string") {
        return json!(written);
    }
    if kind.is_str("boolean") {
        return match written {
            "true" => json!(true),
            "false" => json!(false),
            _ => Value::Null,
        };
    }
    let value = eo_js::string_to_number(written);
    if value.is_finite() {
        eo_js::number_value(value)
    } else {
        Value::Null
    }
}

/// A result holding a `Map`, as a `{"$map": [..]}` marker. The generated binary wire has no
/// way to return a `Map`, so this refuses to serialize into a `serde_json::Value`, which is
/// what the wire does: the JS bindings then run the call through the JSON bridge, which
/// revives the marker. (Copied from `rust/desktop-schedule-rs`'s `WithSets`.)
#[derive(Debug, Default, PartialEq)]
pub struct WithMaps(pub Value);

impl serde::Serialize for WithMaps {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if std::any::type_name::<S::Ok>() == std::any::type_name::<Value>() {
            return Err(serde::ser::Error::custom(
                "TypeError: the port returned a Map, which only the JSON bridge carries",
            ));
        }
        self.0.serialize(s)
    }
}

/// Port of `stepInputValues` (`apps/desktop/src/main/gallery/form.ts:426`).
pub fn step_input_values(
    document: Value,
    blanks: Value,
    answers: Value,
) -> Result<WithMaps, String> {
    let doc = Js::of(&document);
    let answers = Js::of(&answers);
    // A `Map` in insertion order.
    let mut by_step: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut problems: Vec<Value> = Vec::new();

    for blank in iterate(&Js::of(&blanks), "blanks")? {
        let blank = Js::of(&blank);
        if !blank.get("kind")?.is_str("stepInput") {
            continue;
        }
        let key_value = blank.get("key")?;
        let key = match key_value.kind() {
            Kind::String(key) => key,
            // An array has `lastIndexOf` too; with no "." past its first element it is skipped.
            Kind::Array(a) if !a.iter().skip(1).any(|v| Js::of(v).is_str(".")) => continue,
            _ => {
                key_value.get("lastIndexOf")?;
                return Err("TypeError: blank.key.lastIndexOf is not a function".into());
            }
        };
        let Some(at) = key
            .iter()
            .rposition(|u| *u == u16::from(b'.'))
            .filter(|at| *at > 0)
        else {
            continue;
        };
        let step_id = String::from_utf16_lossy(&key[..at]);
        let name = String::from_utf16_lossy(&key[at + 1..]);

        let key = String::from_utf16_lossy(&key);
        let Some(answer) = prop(&answers, &key)? else {
            return Err(
                "TypeError: (answers[blank.key] ?? blank.default).trim is not a function".into(),
            );
        };
        let written = or_else(answer, || blank.get("default"))?;
        let written = trim(&written, "(answers[blank.key] ?? blank.default)")?;
        if written.is_empty() {
            continue;
        }

        let value_type = blank.get("valueType")?;
        let value = parse_input_value(&written, &value_type);
        if value.is_null() {
            problems.push(json!(format!(
                "\"{}\" expects a {}, and \"{written}\" is not one.",
                tpl(&blank.get("label")?),
                tpl(&value_type)
            )));
            continue;
        }
        match by_step.iter_mut().find(|(id, _)| *id == step_id) {
            Some((_, inputs)) => define(inputs, name, value),
            None => {
                let mut inputs = Map::new();
                define(&mut inputs, name, value);
                by_step.push((step_id, inputs));
            }
        }
    }

    for (step_id, inputs) in &by_step {
        let steps = as_list(pipeline_export::document_steps(document.clone())?)?;
        let step = steps
            .iter()
            .map(Js::of)
            .map(|candidate| Ok((candidate.get("id")?.is_str(step_id), candidate.to_value())))
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .find_map(|(hit, step)| hit.then_some(step));
        let step = step.map_or(Js::UNDEFINED, Js::owned);
        let action = if step.is_nullish() {
            Js::UNDEFINED
        } else {
            step.get("entryAction")?
        };
        let Some(module) = module_for(&doc, &action)? else {
            continue;
        };
        let manifest = Js::of(&module).get("manifest")?.to_value();
        let named = if step.is_nullish() {
            Js::UNDEFINED
        } else {
            step.get("name")?
        };
        let named = or_else(named, || Ok(Js::owned(json!(step_id))))?;
        let found = modules::module_input_problems(manifest, Value::Object(inputs.clone()))?;
        for problem in Js::of(&found).array_for("map", "problems")? {
            problems.push(json!(format!("{}: {}", tpl(&named), tpl(&Js::of(problem)))));
        }
    }

    Ok(WithMaps(if problems.is_empty() {
        let pairs: Vec<Value> = by_step
            .into_iter()
            .map(|(id, inputs)| json!([id, inputs]))
            .collect();
        json!({ "ok": true, "byStep": { "$map": pairs } })
    } else {
        json!({ "ok": false, "problems": problems })
    }))
}

/// Port of `runtimeName` (`apps/desktop/src/main/gallery/form.ts:486`).
pub fn runtime_name(id: String) -> Result<Value, String> {
    Ok(runtime_name_of(&Js::owned(json!(id))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(steps: Value, blanks: Value) -> Value {
        json!({
            "pipeline": {}, "steps": steps, "routes": [], "boards": [],
            "modules": [{ "slug": "post", "manifest": { "inputs": {
                "channel": { "type": "string" },
                "timeout": { "type": "number", "default": 900 },
            } } }],
            "template": { "blanks": blanks },
        })
    }

    #[test]
    fn asks_module_inputs_then_blanks_then_repository() {
        let doc = document(
            json!([{ "id": "s", "name": "Post", "type": "module", "entryAction": "post" },
                   { "id": "b", "name": "Build", "type": "builtin", "entryAction": "x" }]),
            json!([{ "key": "repository", "kind": "keyPrefix", "label": "L", "help": "",
                     "required": true, "default": "EO", "connector": null }]),
        );
        let blanks = gallery_blanks(doc.clone()).unwrap_or_default();
        let keys: Vec<&Value> = blanks.iter().map(|b| &b["key"]).collect();
        assert_eq!(
            keys,
            [
                &json!("s.channel"),
                &json!("s.timeout"),
                &json!("repository"),
                &json!("repository-2")
            ]
        );
        assert_eq!(blanks[1]["default"], json!("900"));
        assert_eq!(
            repository_answer(doc, json!({ "repository-2": "  /src  " })),
            Ok("/src".into())
        );
    }

    #[test]
    fn parses_answers_into_the_declared_types() {
        let doc = document(
            json!([{ "id": "s", "name": "Post", "type": "module", "entryAction": "post" }]),
            json!([]),
        );
        let blanks = json!(gallery_blanks(doc.clone()).unwrap_or_default());
        let ok = step_input_values(doc.clone(), blanks.clone(), json!({ "s.timeout": "12" }));
        assert_eq!(
            ok.map(|r| r.0),
            Ok(json!({ "ok": true, "byStep": { "$map": [["s", { "timeout": 12 }]] } }))
        );
        let bad = step_input_values(doc, blanks, json!({ "s.timeout": "12abc" }));
        assert_eq!(
            bad.map(|r| r.0),
            Ok(
                json!({ "ok": false, "problems": ["\"Post · timeout\" expects a number, and \"12abc\" is not one."] })
            )
        );
    }

    #[test]
    fn names_roles_and_runtimes() {
        assert_eq!(
            agent_name_for(&Js::owned(json!("code_reviewer"))),
            Ok("Code reviewer".into())
        );
        assert_eq!(runtime_name("claude".into()), Ok(json!("Claude Code")));
        assert_eq!(
            runtime_name("toString".into()),
            Ok(eo_js::undefined_value())
        );
        let needs = gallery_needs(
            json!({ "roleSlots": [{ "slug": "writer", "recommendedBackend": "codex", "filled": false }],
                    "connectors": [], "missingSecrets": [], "missingBinaries": [], "moduleCount": 1 }),
            eo_js::undefined_value(),
            json!(["claude"]),
        )
        .unwrap_or_default();
        assert_eq!(needs.len(), 2);
        assert_eq!(
            needs[0]["fix"]["label"],
            json!("Use Claude Code for these steps")
        );
    }

    #[test]
    fn brief_asks_the_templates_own_question() {
        let brief = first_item_brief(json!({
            "template": { "title": "T", "description": " D ", "openingQuestion": "  " },
            "project": { "id": "p", "name": "P" }, "pipeline": { "id": "q", "name": "Q" },
        }));
        assert!(brief.is_ok_and(|b| b.contains("> T: D What is the first piece")));
    }
}
