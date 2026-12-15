//! The Rust port of `packages/core/src/suggestions.ts`: the words a suggestion and a diverged
//! pipeline are drawn with, and which channels a diverged pipeline stays editable through.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `documentGraph` and
//! `suggestionDiff` take a function and a `Map` and stay in TypeScript.

#![forbid(unsafe_code)]

use eo_js::{Js, gt};
use serde_json::Value;

// recorded-literal: the constant DIVERGED_EDITABLE_CHANNELS from @eo/core
const DIVERGED_EDITABLE_CHANNELS: [&str; 1] = ["pipeline:save"];

/// `${value}` in a template literal.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// Port of `suggestionTitle` (`packages/core/src/suggestions.ts:86`).
pub fn suggestion_title(pipeline_name: String) -> Result<String, String> {
    Ok(format!("Suggested change to \"{pipeline_name}\""))
}

/// Port of `suggestionBody` (`packages/core/src/suggestions.ts:91`).
pub fn suggestion_body(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let author = input.get("author")?;
    let by = if author.is_null() {
        String::new()
    } else {
        format!(" by {}", tpl(&author))
    };
    let based_on = input.get("basedOn")?;
    let from = if based_on.is_null() {
        String::new()
    } else {
        format!(", based on v{}", tpl(&based_on))
    };
    let name = tpl(&input.get("pipelineName")?);
    Ok(format!(
        "A change to \"{name}\" suggested{by} from a desktop{from}. Approve it to publish it as the next version, or send it back with what you want different."
    ))
}

/// Port of `divergedLine` (`packages/core/src/suggestions.ts:105`).
pub fn diverged_line(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let mut parts = vec!["Edited locally".to_owned()];
    let based_on = input.get("basedOn")?;
    if !based_on.is_null() {
        parts.push(format!("based on v{}", tpl(&based_on)));
    }
    let available = input.get("available")?;
    if !available.is_null() && (based_on.is_null() || gt(&available, &based_on)) {
        parts.push(format!("v{} available", tpl(&available)));
    }
    Ok(parts.join(" · "))
}

/// Port of `editableWhenDiverged` (`packages/core/src/suggestions.ts:150`).
pub fn editable_when_diverged(channel: String) -> Result<bool, String> {
    Ok(DIVERGED_EDITABLE_CHANNELS.contains(&channel.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diverged_line_names_only_newer_versions() {
        let newer = json!({ "basedOn": 6, "available": 7 });
        assert_eq!(
            diverged_line(newer).unwrap(),
            "Edited locally · based on v6 · v7 available"
        );
        let same = json!({ "basedOn": 6, "available": 6 });
        assert_eq!(diverged_line(same).unwrap(), "Edited locally · based on v6");
        assert!(diverged_line(json!(null)).is_err());
    }

    #[test]
    fn body_names_author_and_version() {
        let body = json!({ "pipelineName": "Delivery", "basedOn": 3, "author": "Dana" });
        assert!(suggestion_body(body).unwrap().starts_with(
            "A change to \"Delivery\" suggested by Dana from a desktop, based on v3."
        ));
        assert!(editable_when_diverged("pipeline:save".into()).unwrap());
    }
}
