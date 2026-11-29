//! The Rust port of `apps/desktop/src/main/gallery/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `firstItemBrief` (`apps/desktop/src/main/gallery/firstItemBrief.ts:21`).
pub fn first_item_brief(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `firstItemBrief` from apps/desktop/src/main/gallery/firstItemBrief.ts")
}

/// Port of `openingQuestionOf` (`apps/desktop/src/main/gallery/firstItemBrief.ts:44`).
pub fn opening_question_of(template: serde_json::Value) -> Result<String, String> {
    let _ = &template;
    unimplemented!("port `openingQuestionOf` from apps/desktop/src/main/gallery/firstItemBrief.ts")
}

/// Port of `galleryBlanks` (`apps/desktop/src/main/gallery/form.ts:120`).
pub fn gallery_blanks(document: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &document;
    unimplemented!("port `galleryBlanks` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `repositoryAnswer` (`apps/desktop/src/main/gallery/form.ts:204`).
pub fn repository_answer(
    document: serde_json::Value,
    answers: serde_json::Value,
) -> Result<String, String> {
    let _ = (&document, &answers);
    unimplemented!("port `repositoryAnswer` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `wantsRepository` (`apps/desktop/src/main/gallery/form.ts:227`).
pub fn wants_repository(document: serde_json::Value) -> Result<bool, String> {
    let _ = &document;
    unimplemented!("port `wantsRepository` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `opensPullRequests` (`apps/desktop/src/main/gallery/form.ts:238`).
pub fn opens_pull_requests(document: serde_json::Value) -> Result<bool, String> {
    let _ = &document;
    unimplemented!("port `opensPullRequests` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `forgeCardNeed` (`apps/desktop/src/main/gallery/form.ts:252`).
pub fn forge_card_need(document: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &document;
    unimplemented!("port `forgeCardNeed` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `gallerySteps` (`apps/desktop/src/main/gallery/form.ts:266`).
pub fn gallery_steps(document: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &document;
    unimplemented!("port `gallerySteps` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `galleryRoleSlots` (`apps/desktop/src/main/gallery/form.ts:273`).
pub fn gallery_role_slots(document: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &document;
    unimplemented!("port `galleryRoleSlots` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `galleryNeeds` (`apps/desktop/src/main/gallery/form.ts:300`).
pub fn gallery_needs(
    preflight: serde_json::Value,
    extra: Option<Vec<serde_json::Value>>,
    signed_in: Option<Vec<String>>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&preflight, &extra, &signed_in);
    unimplemented!("port `galleryNeeds` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `stepInputValues` (`apps/desktop/src/main/gallery/form.ts:426`).
pub fn step_input_values(
    document: serde_json::Value,
    blanks: Vec<serde_json::Value>,
    answers: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&document, &blanks, &answers);
    unimplemented!("port `stepInputValues` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `runtimeName` (`apps/desktop/src/main/gallery/form.ts:486`).
pub fn runtime_name(id: String) -> Result<String, String> {
    let _ = &id;
    unimplemented!("port `runtimeName` from apps/desktop/src/main/gallery/form.ts")
}

/// Port of `rememberListed` (`apps/desktop/src/main/gallery/session.ts:64`).
pub fn remember_listed(templates: Vec<serde_json::Value>) -> Result<(), String> {
    let _ = &templates;
    unimplemented!("port `rememberListed` from apps/desktop/src/main/gallery/session.ts")
}

/// Port of `listedTemplate` (`apps/desktop/src/main/gallery/session.ts:82`).
pub fn listed_template(slug: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &slug;
    unimplemented!("port `listedTemplate` from apps/desktop/src/main/gallery/session.ts")
}

/// Port of `listedByToken` (`apps/desktop/src/main/gallery/session.ts:87`).
pub fn listed_by_token(token: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &token;
    unimplemented!("port `listedByToken` from apps/desktop/src/main/gallery/session.ts")
}
