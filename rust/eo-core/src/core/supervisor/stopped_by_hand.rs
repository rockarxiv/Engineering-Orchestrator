//! `supervisor/stoppedByHand.ts`: a run somebody stopped, and the initiation that stop ended
//! (EO-175). The scheduler, and only the scheduler, does not pick the step up again by itself
//! until the item moves, a mention names its own initiation, or a person resumes it.
//!
//! Kept in the settings (`engine.stopped-by-hand`) because the decision outlives the process that
//! took it. The settings repository is not ported yet, so it is asked through
//! [`Unported`](crate::core::unported::Unported) (`getSetting`, `setSetting`, `clearSetting`).

use serde_json::{Value, json};

use super::asked::{field, same};
use crate::core::memory::js::items;
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// Where the stops are kept.
pub const STOPS_KEY: &str = "engine.stopped-by-hand";

fn stops(deps: Deps<'_>) -> Outcome<Vec<Value>> {
    let held = deps.ask("getSetting", vec![json!(STOPS_KEY), json!([])])?;
    Ok(items(Some(&held)).to_vec())
}

fn write(deps: Deps<'_>, remaining: Vec<Value>) -> Outcome<()> {
    if remaining.is_empty() {
        deps.ask("clearSetting", vec![json!(STOPS_KEY)])?;
    } else {
        deps.ask(
            "setSetting",
            vec![json!(STOPS_KEY), Value::Array(remaining)],
        )?;
    }
    Ok(())
}

/// `recordStop(db, itemId, initiationId)`: one stop per item, and stops of items that are gone
/// dropped on the way past.
pub fn record_stop(deps: Deps<'_>, item_id: &str, initiation_id: &str) -> Outcome<()> {
    let mut remaining = Vec::new();
    for stop in stops(deps)? {
        if same(&field(&stop, "itemId"), &json!(item_id)) {
            continue;
        }
        let other = field(&stop, "itemId");
        let exists = match other.as_str() {
            Some(other) => deps.get_item(other)?.is_some(),
            None => false,
        };
        if exists {
            remaining.push(stop);
        }
    }
    remaining.push(json!({ "itemId": item_id, "initiationId": initiation_id }));
    write(deps, remaining)
}

/// `stopStands(db, itemId, initiationId)`: whether the scheduler still stands off this item. A
/// stop naming another initiation has been overtaken, and is dropped here.
pub fn stop_stands(deps: Deps<'_>, item_id: &str, initiation_id: &str) -> Outcome<bool> {
    let existing = stops(deps)?;
    let Some(stop) = existing
        .iter()
        .find(|candidate| same(&field(candidate, "itemId"), &json!(item_id)))
    else {
        return Ok(false);
    };
    if same(&field(stop, "initiationId"), &json!(initiation_id)) {
        return Ok(true);
    }
    let remaining = existing
        .iter()
        .filter(|candidate| !same(&field(candidate, "itemId"), &json!(item_id)))
        .cloned()
        .collect();
    write(deps, remaining)?;
    Ok(false)
}

/// `clearStop(db, itemId)`: a person putting the item back in the scheduler's hands.
pub fn clear_stop(deps: Deps<'_>, item_id: &str) -> Outcome<()> {
    let existing = stops(deps)?;
    if !existing
        .iter()
        .any(|stop| same(&field(stop, "itemId"), &json!(item_id)))
    {
        return Ok(());
    }
    let remaining = existing
        .iter()
        .filter(|stop| !same(&field(stop, "itemId"), &json!(item_id)))
        .cloned()
        .collect();
    write(deps, remaining)
}
