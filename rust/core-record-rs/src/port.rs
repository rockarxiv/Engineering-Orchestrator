//! The Rust port of `packages/core/src/record.ts`: the sentences the record contract reports
//! superseded moves, dropped claims, refusals and takeovers with. The rest of the file is zod
//! schemas, which stay in TypeScript.
//!
//! `stepRefusalLine` reads `refusal` with JS semantics (`eo_js`): template literals print with
//! `ToString`, and `readerId` stays a JS value because `holder.id === readerId` tells
//! `undefined` (omitted, as `domainCommands.ts` calls it) from `null`. A `why` no case names
//! falls out of the `switch`, and the function returns `undefined`.

#![forbid(unsafe_code)]

use eo_js::{Js, undefined_value};
use serde_json::Value;

/// How a device with no better name for the other party refers to them.
const SOMEONE_ELSE: &str = "someone else";

/// Port of `supersededLine` (`packages/core/src/record.ts:1743`).
pub fn superseded_line(item_key: String, by: String, to_step_id: String) -> Result<String, String> {
    Ok(format!(
        "Your move of {item_key} was superseded by {by}'s. \
         It had already moved on the record, so EO dropped your move and this {item_key} is where the record has it ({to_step_id})."
    ))
}

/// Port of `claimDroppedLine` (`packages/core/src/record.ts:1761`).
pub fn claim_dropped_line(item_key: String, holder: String) -> Result<String, String> {
    Ok(format!(
        "Your claim on {item_key} was dropped: {holder} already holds it. \
         Their claim reached your organisation's record first, so {item_key} stays with {holder}."
    ))
}

/// `${value ?? fallback}`.
fn or_else(value: &Js<'_>, fallback: &str) -> String {
    if value.is_nullish() {
        fallback.to_owned()
    } else {
        value.to_js_string()
    }
}

/// Port of `stepRefusalLine` (`packages/core/src/record.ts:1786`).
pub fn step_refusal_line(
    item_key: String,
    act: String,
    refusal: Value,
    reader_id: Value,
) -> Result<Value, String> {
    let (refusal, reader_id) = (Js::of(&refusal), Js::of(&reader_id));
    let what = format!("Your {act} on {item_key} was not applied");
    let held = refusal.get("holder")?;
    let holder = if held.is_null() {
        Js::owned(Value::Null)
    } else if held.get("id")?.strict_eq(&reader_id) {
        let name = refusal.get("holder")?.get("name")?.to_js_string();
        Js::owned(Value::String(format!("you ({name})")))
    } else {
        Js::owned(refusal.get("holder")?.get("name")?.to_value())
    };
    let why = refusal.get("why")?;
    let group = || Ok::<_, String>(refusal.get("groupName")?.to_js_string());
    let line = if why.is_str("notInGroup") {
        let g = group()?;
        format!(
            "{what}: {item_key} waits on {g}, and you are not in {g}. \
             Only somebody in {g} can claim it or decide on it."
        )
    } else if why.is_str("heldBy") {
        format!(
            "{what}: {} holds it, and on a step that waits on {} only the person \
             holding the item decides. Take it over from {} first if you need to act on it.",
            or_else(&holder, SOMEONE_ELSE),
            group()?,
            or_else(&holder, "them"),
        )
    } else if why.is_str("unclaimed") {
        format!(
            "{what}: nobody holds it yet, and on a step that waits on {} a decision needs a holder. Claim it first, then decide.",
            group()?
        )
    } else if why.is_str("stale") {
        let now = if holder.is_null() {
            "nobody holds it now".to_owned()
        } else {
            format!("it is held by {} now", holder.to_js_string())
        };
        format!(
            "{what}: it has changed hands since you were warned, and {now}. \
             Nothing was taken from anybody; look again before taking it over."
        )
    } else if why.is_str("notGroupStep") {
        let still = if holder.is_null() {
            String::new()
        } else {
            format!(", and it is still held by {}", holder.to_js_string())
        };
        format!(
            "{what}: {item_key} has moved on and no longer waits on a group, so there is nothing to take over. \
             Nothing was taken from anybody{still}."
        )
    } else if why.is_str("entryRules") {
        let sentence = refusal.get("sentence")?;
        format!(
            "{what}: {}",
            or_else(&sentence, "the pipeline it was moved to refused it.")
        )
    } else {
        return Ok(undefined_value());
    };
    Ok(Value::String(line))
}

/// Port of `editAwaitingHoldLine` (`packages/core/src/record.ts:1830`).
pub fn edit_awaiting_hold_line(item_key: String, group_name: String) -> Result<String, String> {
    Ok(format!(
        "Your edit on {item_key} was not applied: it is not yours yet. Your claim or takeover is still waiting for your \
         organisation's record, and on a step that waits on {group_name} only the person holding the item may change it. \
         Edit it again once the record has confirmed it is yours."
    ))
}

/// Port of `takeoverLine` (`packages/core/src/record.ts:1843`).
pub fn takeover_line(taker: String, previous: String) -> Result<String, String> {
    Ok(format!("{taker} took this over from {previous}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(why: &str, holder: Value, reader: Value) -> Value {
        let refusal = json!({ "why": why, "groupName": "Design", "holder": holder });
        step_refusal_line("DES-4".into(), "decision".into(), refusal, reader).unwrap()
    }

    #[test]
    fn refusals_name_somebody() {
        let anna = json!({ "id": "p1", "name": "Anna" });
        let head = "Your decision on DES-4 was not applied: ";
        assert_eq!(
            line("notInGroup", json!(null), json!(null)),
            json!(format!(
                "{head}DES-4 waits on Design, and you are not in Design. Only somebody in Design can claim it or decide on it."
            ))
        );
        let held = line("heldBy", anna.clone(), json!("p1"));
        assert!(held.as_str().unwrap().contains("you (Anna) holds it"));
        assert!(held.as_str().unwrap().contains("from you (Anna) first"));
        let nobody = line("heldBy", json!(null), undefined_value());
        assert!(nobody.as_str().unwrap().contains(": someone else holds it"));
        assert!(nobody.as_str().unwrap().contains("from them first"));
        assert!(
            line("unclaimed", json!(null), json!(null))
                .as_str()
                .unwrap()
                .contains("waits on Design a decision")
        );
        assert!(
            line("stale", anna.clone(), json!(null))
                .as_str()
                .unwrap()
                .contains("it is held by Anna now.")
        );
        assert!(
            line("stale", json!(null), json!(null))
                .as_str()
                .unwrap()
                .contains("nobody holds it now.")
        );
        assert!(
            line("notGroupStep", anna.clone(), json!(null))
                .as_str()
                .unwrap()
                .ends_with(", and it is still held by Anna.")
        );
        assert!(
            line("notGroupStep", json!(null), json!(null))
                .as_str()
                .unwrap()
                .ends_with("from anybody.")
        );
        assert_eq!(
            line("entryRules", json!(null), json!(null)),
            json!(format!("{head}the pipeline it was moved to refused it."))
        );
        assert_eq!(line("other", json!(null), json!(null)), undefined_value());
    }

    #[test]
    fn holder_ids_compare_strictly() {
        // A holder with no id is the reader when the reader is omitted, not when it is null.
        let nameless = json!({ "name": "Kim" });
        assert!(
            line("stale", nameless.clone(), undefined_value())
                .as_str()
                .unwrap()
                .contains("held by you (Kim) now")
        );
        assert!(
            line("stale", nameless, json!(null))
                .as_str()
                .unwrap()
                .contains("held by Kim now")
        );
        // A holder whose name is null is `=== null`; one without a name is `undefined`.
        assert!(
            line("stale", json!({ "id": "x", "name": null }), json!(null))
                .as_str()
                .unwrap()
                .contains("nobody holds it now")
        );
        assert!(
            line("stale", json!({ "id": "x" }), json!(null))
                .as_str()
                .unwrap()
                .contains("held by undefined now")
        );
        assert!(
            line("heldBy", json!({ "id": "x" }), json!(null))
                .as_str()
                .unwrap()
                .contains(": someone else holds it")
        );
        let err = step_refusal_line("K".into(), "move".into(), json!({}), json!(null)).unwrap_err();
        assert_eq!(
            err,
            "TypeError: Cannot read properties of undefined (reading 'id')"
        );
    }

    #[test]
    fn plain_lines() {
        assert_eq!(
            takeover_line("Dana".into(), "Anna".into()).unwrap(),
            "Dana took this over from Anna."
        );
        assert!(
            superseded_line("K-1".into(), "Anna".into(), "s".into())
                .unwrap()
                .ends_with("this K-1 is where the record has it (s).")
        );
        assert!(
            claim_dropped_line("K-1".into(), "Anna".into())
                .unwrap()
                .ends_with("so K-1 stays with Anna.")
        );
        assert!(
            edit_awaiting_hold_line("K-1".into(), "Design".into())
                .unwrap()
                .contains("waits on Design only")
        );
    }
}
