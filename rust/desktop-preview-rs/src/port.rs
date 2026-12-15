//! The Rust port of `apps/desktop/src/main/preview.ts`: what a preview says instead of doing
//! something (EO-313).
//!
//! A faithful translation: `inputs` is read as `Object.entries` reads it, and each value is
//! printed as `printed` prints it, so an input the types never promised answers (or throws) as
//! the original does. `previewBuiltinRunner` returns a function and stays in TypeScript.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::Value;

/// The line a preview's dispatch context carries, under the task.
const PREVIEW_TASK_NOTE: &str = concat!(
    "**This item is a preview.** Nothing here reaches anybody: no message is sent, no file is written outside ",
    "this run's own empty directory, and nothing is charged. Answer as you would for real work — the point is to ",
    "show what the pipeline does — but treat every side effect as something you describe rather than perform."
);

/// A `Set` or `Map` marker's tag, when the value is one.
fn collection_tag<'v>(value: &Js<'v>) -> Option<&'v str> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let tag = o.keys().next()?.as_str();
    (tag == "$set" || tag == "$map").then_some(tag)
}

/// `JSON.stringify(text)` on UTF-16 code units: serde_json's escapes are JS's, and a lone
/// surrogate is written as its `\\u` escape.
fn json_quote(units: &[u16]) -> String {
    let mut out = String::from("\"");
    for unit in char::decode_utf16(units.iter().copied()) {
        let quoted = unit.map_or_else(
            |e| format!("\"\\u{:04x}\"", e.unpaired_surrogate()),
            |c| Value::from(c.to_string()).to_string(),
        );
        out.push_str(&quoted[1..quoted.len() - 1]);
    }
    out.push('"');
    out
}

/// One input as the transcript prints it: strings quoted, everything else bare.
fn printed(value: &Js<'_>) -> String {
    match (collection_tag(value), value.kind()) {
        (Some("$set"), _) => "[object Set]".into(),
        (Some(_), _) => "[object Map]".into(),
        (None, Kind::String(u)) => json_quote(&u),
        (None, _) => value.to_js_string(),
    }
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `Object.entries(value)`, each pair already printed as `key: value`.
fn printed_entries(value: &Js<'_>) -> Result<Vec<String>, String> {
    if collection_tag(value).is_some() {
        return Ok(Vec::new());
    }
    let pair = |key: &dyn std::fmt::Display, v: &Js<'_>| format!("{key}: {}", printed(v));
    Ok(match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Bool(_) | Kind::Number(_) => Vec::new(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| format!("{i}: {}", json_quote(std::slice::from_ref(unit))))
            .collect(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| pair(&i, &Js::of(v)))
            .collect(),
        Kind::Object(o) => {
            let mut indexed: Vec<(u32, &Value)> = o
                .iter()
                .filter_map(|(k, v)| array_index(k).map(|i| (i, v)))
                .collect();
            indexed.sort_by_key(|(i, _)| *i);
            let named = o.iter().filter(|(k, _)| array_index(k).is_none());
            indexed
                .into_iter()
                .map(|(i, v)| pair(&i, &Js::of(v)))
                .chain(named.map(|(k, v)| pair(k, &Js::of(v))))
                .collect()
        }
    })
}

/// Port of `wouldHaveSentLine` (`apps/desktop/src/main/preview.ts:44`).
pub fn would_have_sent_line(name: String, inputs: Value) -> Result<String, String> {
    let declared = printed_entries(&Js::of(&inputs))?.join(", ");
    let what = if declared.is_empty() {
        name
    } else {
        format!("{name} — {declared}")
    };
    Ok(format!(
        "Would have sent: {what}.\nNothing ran and nothing was sent: this item is a preview."
    ))
}

/// Port of `contextIsPreview` (`apps/desktop/src/main/preview.ts:112`).
pub fn context_is_preview(context: String) -> Result<bool, String> {
    Ok(context.contains(PREVIEW_TASK_NOTE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn has(inputs: Value, part: &str) -> bool {
        would_have_sent_line("Post".into(), inputs).is_ok_and(|line| line.contains(part))
    }

    #[test]
    fn prints_inputs_in_js_property_order() {
        let ordered = json!({"channel": "#m", "2": 1, "wait": 30, "1": null});
        assert!(has(
            ordered,
            "sent: Post — 1: null, 2: 1, channel: \"#m\", wait: 30.\n"
        ));
        assert!(has(
            json!({}),
            "Would have sent: Post.\nNothing ran and nothing was sent"
        ));
    }

    #[test]
    fn reads_odd_inputs_as_object_entries_does() {
        assert!(would_have_sent_line("a".into(), Value::Null).is_err());
        assert!(would_have_sent_line("a".into(), json!({"$undefined": true})).is_err());
        assert!(has(json!({"$set": [1]}), "sent: Post.\n"));
        assert!(has(
            json!("x\"\u{1}"),
            "0: \"x\", 1: \"\\\"\", 2: \"\\u0001\"."
        ));
        assert!(has(
            json!([[1, 2], {"$map": []}]),
            "0: 1,2, 1: [object Map]."
        ));
        assert!(has(json!({"$utf16": [0xD83D]}), "0: \"\\ud83d\"."));
    }

    #[test]
    fn recognises_a_preview_context() {
        assert!(context_is_preview(format!("task\n\n{PREVIEW_TASK_NOTE}\n")).unwrap());
        assert!(!context_is_preview("task".into()).unwrap());
    }
}
