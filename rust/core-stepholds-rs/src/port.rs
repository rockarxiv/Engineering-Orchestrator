//! The Rust port of `packages/core/src/stepHolds.ts`: the sentence for a step that cannot go
//! because items sit on it.
//!
//! A faithful translation: the hold is read with JS semantics (`eo_js`), so a value the types
//! never promised prints as the template literal prints it.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::{Value, json};

/// Port of `stepHoldsItemsMessage` (`packages/core/src/stepHolds.ts:55`).
pub fn step_holds_items_message(hold: Value) -> Result<String, String> {
    let hold = Js::of(&hold);
    let one = Js::owned(json!(1));
    let lead = if hold.get("count")?.strict_eq(&one) {
        format!(
            "{} has 1 item on it. Move it before removing the step.",
            hold.get("stepName")?.to_js_string()
        )
    } else {
        format!(
            "{} has {} items on it. Move them before removing the step.",
            hold.get("stepName")?.to_js_string(),
            hold.get("count")?.to_js_string()
        )
    };
    if hold.get("archived")?.strict_eq(&Js::owned(json!(0))) {
        return Ok(lead);
    }
    if hold.get("archived")?.strict_eq(&hold.get("count")?) {
        return Ok(if hold.get("count")?.strict_eq(&one) {
            format!("{lead} It is archived — restore it first.")
        } else {
            format!("{lead} All of them are archived — restore them first.")
        });
    }
    Ok(if hold.get("archived")?.strict_eq(&one) {
        format!("{lead} 1 of them is archived — restore it first.")
    } else {
        format!(
            "{lead} {} of them are archived — restore them first.",
            hold.get("archived")?.to_js_string()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hold(count: i64, archived: i64) -> Value {
        json!({ "stepName": "Review", "count": count, "archived": archived })
    }

    #[test]
    fn counts_and_plurals() {
        assert_eq!(
            step_holds_items_message(hold(1, 0)).unwrap(),
            "Review has 1 item on it. Move it before removing the step."
        );
        assert!(
            step_holds_items_message(hold(4, 4))
                .unwrap()
                .ends_with("All of them are archived — restore them first.")
        );
        assert!(
            step_holds_items_message(hold(5, 3))
                .unwrap()
                .ends_with("3 of them are archived — restore them first.")
        );
    }

    #[test]
    fn missing_fields_print_as_undefined() {
        assert!(
            step_holds_items_message(json!({}))
                .unwrap()
                .starts_with("undefined has undefined items")
        );
        assert!(step_holds_items_message(Value::Null).is_err());
    }
}
