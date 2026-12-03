//! `supervisor/reviewCriteria.ts`: what EO says instead of reviewing an item that declares nothing
//! to judge it against (EO-213), how it recognises that refusal afterwards, and whether an item
//! declares no criteria by the name its type's shape gives the field (KAN-147).
//!
//! The words come from `blockerWords` (`desktop-supervisor-rs`), so the refusal in the thread,
//! the answer to "why is nothing happening?" and a turned-down rerun say one thing; the shape's
//! fields are `core-schemas-specshape-rs`'s and the criteria `core-domain-rs`'s (CORE.md rule 6).

use serde_json::Value;

use super::asked::field;
use super::dispatch_blockers::blocker_words;
use super::manual_dispatch::newest_parked_run;
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::store::Outcome;
use crate::core::unported::Deps;
use crate::ported::js_trim;

/// How every refusal of a criteria-less review opens, and how EO finds its own refusal again.
const REFUSAL_OPENING: &str = "EO did not start this review: ";

/// `missingCriteriaRefusal(item, shape)`.
pub fn missing_criteria_refusal(item: &Value, shape: &Value) -> Outcome<String> {
    let words = blocker_words(&serde_json::json!({ "kind": "no_acceptance_criteria" }))?;
    let condition = text(&words, "condition").unwrap_or_default();
    let fix = text(&words, "fix").unwrap_or_default();
    let mut paragraphs = vec![
        format!("{REFUSAL_OPENING}{condition}."),
        format!(
            "{fix} Nothing else is needed — the next tick starts the review by itself once at least one is there."
        ),
    ];
    let offered =
        core_schemas_specshape_rs::port::criteria_offer_field(shape.clone()).map_err(thrown)?;
    let value = offered.as_ref().and_then(|offered| {
        let name = eo_js::Js::of(&field(offered, "name")).to_js_string();
        get(item, "spec")
            .filter(|spec| !spec.is_null())
            .and_then(|spec| get(spec, &name))
            .cloned()
    });
    let demanded = core_schemas_specshape_rs::port::criteria_field(shape.clone())
        .map_err(thrown)?
        .is_some_and(|criteria| get(&criteria, "required") == Some(&Value::Bool(true)));
    if let (Some(offered), false, Some(Value::String(value))) = (offered, demanded, value)
        && !js_trim(&value).is_empty()
    {
        let name = eo_js::Js::of(&field(&offered, "name")).to_js_string();
        let kind = eo_js::Js::of(&field(item, "type")).to_js_string();
        paragraphs.push(format!(
            "A {kind} is not required to declare any — the fields it must arrive with are its bar — so EO has not turned this one's \"{name}\" into a criterion for you. If the fix should be judged against it, that is one line to add:"
        ));
        paragraphs.push(format!("> {}", js_trim(&value).replace('\n', "\n> ")));
    }
    Ok(paragraphs.join("\n\n"))
}

/// `parkedForMissingCriteria(db, itemId)`: whether the run parking this item is EO's own criteria
/// refusal, which never reached a provider.
pub fn parked_for_missing_criteria(deps: Deps<'_>, item_id: &str) -> Outcome<bool> {
    let Some(parked) = newest_parked_run(deps, item_id)? else {
        return Ok(false);
    };
    if !field(&parked, "threadId").is_null() {
        return Ok(false);
    }
    let error = match get(&parked, "error") {
        None | Some(Value::Null) => String::new(),
        Some(error) => eo_js::Js::of(error).to_js_string(),
    };
    Ok(is_missing_criteria_ask(&error))
}

/// `isMissingCriteriaAsk(text)`: whether this run error or comment body is that refusal.
pub fn is_missing_criteria_ask(text: &str) -> bool {
    text.starts_with(REFUSAL_OPENING)
}

/// `declaresNoCriteria(item, shape)`.
pub fn declares_no_criteria(item: &Value, shape: &Value) -> Outcome<bool> {
    let criteria = core_domain_rs::port::acceptance_criteria_of(item.clone(), shape.clone())
        .map_err(thrown)?;
    Ok(items(Some(&criteria)).is_empty())
}
