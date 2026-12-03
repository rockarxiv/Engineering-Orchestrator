//! What a `scenario` turn returns, read through `ScenarioOutputSchema`
//! (`packages/core/src/schemas/scenario.ts`) as zod's `safeParse` decides it (invariant 5: the
//! scenario chat posts what the schema accepted, never the raw claim). Only whether a value passes
//! and what it parses to matter here: a failure is never shown, it is the turn the poster skips.
//!
//! The data is zod's: every default written in (`questions: []`, and `null` for `testId`,
//! `diagnosis`, `change` and `changeProposalId`, and for a change's `manifest`), unknown keys
//! dropped, the proposal id trimmed, a change's manifest read through
//! [`module_manifest`](super::module_manifest).

use serde_json::{Map, Value, json};

use super::module_manifest;

/// `z.string().min(1)`.
fn filled(value: Option<&Value>) -> Option<Value> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => Some(Value::String(text.clone())),
        _ => None,
    }
}

/// `<schema>.nullable().default(null)`: `Some(Null)` for absent or `null`, else what `check` makes
/// of it.
fn nullable(value: Option<&Value>, check: impl Fn(&Value) -> Option<Value>) -> Option<Value> {
    match value {
        None | Some(Value::Null) => Some(Value::Null),
        Some(value) => check(value),
    }
}

/// `z.array(element).min(low).max(high)`.
fn array(
    value: &Value,
    low: usize,
    high: usize,
    element: impl Fn(&Value) -> Option<Value>,
) -> Option<Value> {
    let items = value.as_array()?;
    let read: Vec<Value> = items.iter().map(element).collect::<Option<_>>()?;
    (low..=high)
        .contains(&read.len())
        .then_some(Value::Array(read))
}

/// `DiscussionQuestionSchema`: `{ id, question, why, options }`, two to five non-empty options.
fn question(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    Some(json!({
        "id": filled(object.get("id"))?,
        "question": filled(object.get("question"))?,
        "why": filled(object.get("why"))?,
        "options": array(object.get("options")?, 2, 5, |option| filled(Some(option)))?,
    }))
}

/// `z.number().int().min(1)`: a safe integer of at least one.
fn line(value: Option<&Value>) -> Option<Value> {
    let number = value?.as_f64()?;
    (number.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&number))
        .then(|| value.cloned())
        .flatten()
}

/// `ScenarioDiagnosisSchema`.
fn diagnosis(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let calls = |key: &str| array(object.get(key)?, 0, 40, |call| filled(Some(call)));
    let lines = array(object.get("lines")?, 1, 6, |range| {
        let range = range.as_object()?;
        Some(json!({ "from": line(range.get("from"))?, "to": line(range.get("to"))? }))
    });
    Some(json!({ "scripted": calls("scripted")?, "made": calls("made")?, "lines": lines? }))
}

/// `ModuleChangeSchema`: `{ summary, code, manifest }`, the manifest `null` where it leaves it.
pub fn module_change(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let summary = filled(object.get("summary"))?;
    let code = filled(object.get("code"))?;
    let manifest = nullable(object.get("manifest"), |manifest| {
        module_manifest::parse(manifest).ok()
    })?;
    Some(json!({ "summary": summary, "code": code, "manifest": manifest }))
}

/// `ModuleChangeProposalIdSchema`: `z.string().trim().min(1)`.
fn proposal_id(value: &Value) -> Option<Value> {
    let trimmed = crate::ported::js_trim(value.as_str()?);
    (!trimmed.is_empty()).then(|| Value::String(trimmed.to_owned()))
}

/// `ScenarioOutputSchema.safeParse(value)`: the output, where it passes.
pub fn scenario_output(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let message = filled(object.get("message"))?;
    let questions = match object.get("questions") {
        None => json!([]),
        Some(questions) => array(questions, 0, 6, question)?,
    };
    let test_id = nullable(object.get("testId"), |id| filled(Some(id)))?;
    let diagnosis = nullable(object.get("diagnosis"), diagnosis)?;
    let change = nullable(object.get("change"), module_change)?;
    let change_proposal_id = nullable(object.get("changeProposalId"), proposal_id)?;
    // The three refinements: a diagnosis names its case; a change is given one way; a turn asks or
    // proposes, never both.
    if !diagnosis.is_null() && test_id.is_null() {
        return None;
    }
    if !change.is_null() && !change_proposal_id.is_null() {
        return None;
    }
    let asks = questions.as_array().is_some_and(|asked| !asked.is_empty());
    if asks && (!change.is_null() || !change_proposal_id.is_null()) {
        return None;
    }
    let mut output = Map::new();
    output.insert("message".into(), message);
    output.insert("questions".into(), questions);
    output.insert("testId".into(), test_id);
    output.insert("diagnosis".into(), diagnosis);
    output.insert("change".into(), change);
    output.insert("changeProposalId".into(), change_proposal_id);
    Some(Value::Object(output))
}
