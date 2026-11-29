//! The Rust port of `apps/desktop/src/main/roles/conversationSteps.ts`: what a conversation
//! turn overrides on the provider.
//!
//! A faithful translation: the item is read with JS semantics (`eo_js`), so an item the types
//! never promised answers (or throws) as the original does.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value};

/// Where the assistant's conversation lives.
const ASSIST_STEP: &str = "assist";
/// Where a module's scenario chat lives.
const SCENARIO_STEP: &str = "scenario";
/// Where each room keeps its settings in `items.spec`, by the step it lives on.
const CONVERSATION_SETTINGS_KEY: [(&str, &str); 2] =
    [(ASSIST_STEP, "assist"), (SCENARIO_STEP, "scenario")];
/// What `Object.prototype` answers for a key a plain object literal does not hold itself.
const PROTOTYPE_METHODS: [&str; 10] = [
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "toLocaleString",
];

/// `CONVERSATION_SETTINGS_KEY[key]` as the property key `spec` is then read with: the room's
/// own key, or what an inherited `Object.prototype` member turns into as a property key.
fn settings_key(key: &str) -> Option<String> {
    if let Some((_, settings)) = CONVERSATION_SETTINGS_KEY
        .iter()
        .find(|(step, _)| *step == key)
    {
        return Some((*settings).to_owned());
    }
    match key {
        "constructor" => Some("function Object() { [native code] }".into()),
        "__proto__" => Some("[object Object]".into()),
        _ => PROTOTYPE_METHODS
            .contains(&key)
            .then(|| format!("function {key}() {{ [native code] }}")),
    }
}

/// `value !== false`.
fn not_false(value: &Js<'_>) -> bool {
    !matches!(value.kind(), Kind::Bool(false))
}

/// Port of `conversationTurnOptions` (`apps/desktop/src/main/roles/conversationSteps.ts:124`).
pub fn conversation_turn_options(item: Value) -> Result<Value, String> {
    let item = Js::of(&item);
    let step_id = item.get("stepId")?;
    let settings_key = if step_id.is_null() {
        None
    } else {
        settings_key(&step_id.to_js_string())
    };
    let Some(settings_key) = settings_key else {
        return Ok(Value::Object(Map::new()));
    };
    let spec = item.get("spec")?;
    let settings = if spec.is_nullish() {
        Js::UNDEFINED
    } else {
        spec.get(&settings_key)?
    };
    // `typeof null === "object"`, and an array is one too — neither has the
    // fields below. Either is read as no settings at all.
    let empty = Value::Object(Map::new());
    let value = match settings.kind() {
        Kind::Object(_) => settings,
        _ => Js::of(&empty),
    };
    let mut options = Map::new();
    for key in ["model", "reasoningEffort"] {
        let field = value.get(key)?;
        if matches!(field.kind(), Kind::String(ref u) if !u.is_empty()) {
            options.insert(key.into(), field.to_value());
        }
    }
    options.insert(
        "showReasoning".into(),
        Value::Bool(not_false(&value.get("showReasoning")?)),
    );
    options.insert("streamDeltas".into(), Value::Bool(true));
    options.insert("streamAnswer".into(), Value::Bool(true));
    if item.get("stepId")?.is_str(ASSIST_STEP) && not_false(&value.get("suggestReplies")?) {
        options.insert("suggestNextMessage".into(), Value::Bool(true));
    }
    Ok(Value::Object(options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(item: Value) -> Value {
        conversation_turn_options(item).unwrap()
    }

    #[test]
    fn reads_each_rooms_settings() {
        let assist = json!({"stepId": "assist", "spec": {"assist": {"model": "m", "reasoningEffort": "", "suggestReplies": false}}});
        assert_eq!(
            options(assist),
            json!({"model": "m", "showReasoning": true, "streamDeltas": true, "streamAnswer": true})
        );
        let scenario =
            json!({"stepId": "scenario", "spec": {"scenario": {"showReasoning": false}}});
        assert_eq!(
            options(scenario),
            json!({"showReasoning": false, "streamDeltas": true, "streamAnswer": true})
        );
        let listed = json!({"stepId": "assist", "spec": {"assist": ["model"]}});
        assert_eq!(
            options(listed),
            json!({"showReasoning": true, "streamDeltas": true, "streamAnswer": true, "suggestNextMessage": true})
        );
    }

    #[test]
    fn off_every_room_is_no_override() {
        assert_eq!(options(json!({"stepId": null})), json!({}));
        assert_eq!(
            options(json!({"stepId": "todo", "spec": {"todo": {"model": "m"}}})),
            json!({})
        );
        assert_eq!(options(json!(7)), json!({}));
        assert!(conversation_turn_options(Value::Null).is_err());
    }

    #[test]
    fn inherited_keys_and_coerced_step_ids_answer_as_js_does() {
        let on = json!({"showReasoning": true, "streamDeltas": true, "streamAnswer": true});
        assert_eq!(options(json!({"stepId": "toString"})), on);
        let key = "function Object() { [native code] }";
        assert_eq!(
            options(json!({"stepId": "constructor", "spec": {key: {"model": "x"}}}))["model"],
            "x"
        );
        assert_eq!(
            options(json!({"stepId": ["assist"], "spec": {"assist": {}}})),
            on
        );
    }
}
