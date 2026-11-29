//! The Rust port of `packages/core/src/schemas/actionDefinition.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `isUndispatchedAction` (`packages/core/src/schemas/actionDefinition.ts:72`).
pub fn is_undispatched_action(action: String) -> Result<bool, String> {
    let _ = &action;
    unimplemented!("port `isUndispatchedAction` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `fieldsFromList` (`packages/core/src/schemas/actionDefinition.ts:337`).
pub fn fields_from_list(fields: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &fields;
    unimplemented!("port `fieldsFromList` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `proposedActionDraft` (`packages/core/src/schemas/actionDefinition.ts:349`).
pub fn proposed_action_draft(proposed: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &proposed;
    unimplemented!("port `proposedActionDraft` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `proposedActionChange` (`packages/core/src/schemas/actionDefinition.ts:426`).
pub fn proposed_action_change(
    existing: Option<serde_json::Value>,
    proposed: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&existing, &proposed);
    unimplemented!("port `proposedActionChange` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `actionAnswerDocument` (`packages/core/src/schemas/actionDefinition.ts:457`).
pub fn action_answer_document(definition: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &definition;
    unimplemented!("port `actionAnswerDocument` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `actionShapeFromSchema` (`packages/core/src/schemas/actionDefinition.ts:509`).
pub fn action_shape_from_schema(document: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &document;
    unimplemented!(
        "port `actionShapeFromSchema` from packages/core/src/schemas/actionDefinition.ts"
    )
}

/// Port of `renderActionDefinitionTask` (`packages/core/src/schemas/actionDefinition.ts:547`).
pub fn render_action_definition_task(definition: serde_json::Value) -> Result<String, String> {
    let _ = &definition;
    unimplemented!(
        "port `renderActionDefinitionTask` from packages/core/src/schemas/actionDefinition.ts"
    )
}

/// Port of `actionAnswerSummary` (`packages/core/src/schemas/actionDefinition.ts:560`).
pub fn action_answer_summary(answer: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &answer;
    unimplemented!("port `actionAnswerSummary` from packages/core/src/schemas/actionDefinition.ts")
}

/// Port of `keptDefinitionsNote` (`packages/core/src/schemas/actionDefinition.ts:576`).
pub fn kept_definitions_note(kept: Vec<serde_json::Value>) -> Result<String, String> {
    let _ = &kept;
    unimplemented!("port `keptDefinitionsNote` from packages/core/src/schemas/actionDefinition.ts")
}
