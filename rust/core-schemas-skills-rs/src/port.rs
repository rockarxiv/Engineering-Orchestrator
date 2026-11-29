//! The Rust port of `packages/core/src/schemas/skills.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `skillInRunScope` (`packages/core/src/schemas/skills.ts:94`).
pub fn skill_in_run_scope(
    scope: serde_json::Value,
    run: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&scope, &run);
    unimplemented!("port `skillInRunScope` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillsForRun` (`packages/core/src/schemas/skills.ts:112`).
pub fn skills_for_run(
    skills: Vec<serde_json::Value>,
    run: Option<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&skills, &run);
    unimplemented!("port `skillsForRun` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillAuthorLabel` (`packages/core/src/schemas/skills.ts:216`).
pub fn skill_author_label(author: serde_json::Value) -> Result<String, String> {
    let _ = &author;
    unimplemented!("port `skillAuthorLabel` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillVersionActionLabel` (`packages/core/src/schemas/skills.ts:234`).
pub fn skill_version_action_label(action: serde_json::Value) -> Result<String, String> {
    let _ = &action;
    unimplemented!("port `skillVersionActionLabel` from packages/core/src/schemas/skills.ts")
}

/// Port of `isAgentSkillAuthor` (`packages/core/src/schemas/skills.ts:258`).
pub fn is_agent_skill_author(author: serde_json::Value) -> Result<bool, String> {
    let _ = &author;
    unimplemented!("port `isAgentSkillAuthor` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillAuthorFromActingAgent` (`packages/core/src/schemas/skills.ts:268`).
pub fn skill_author_from_acting_agent(
    acting_agent_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let _ = &acting_agent_id;
    unimplemented!("port `skillAuthorFromActingAgent` from packages/core/src/schemas/skills.ts")
}

/// Port of `runsWithoutLoadLabel` (`packages/core/src/schemas/skills.ts:310`).
pub fn runs_without_load_label(runs: f64) -> Result<String, String> {
    let _ = &runs;
    unimplemented!("port `runsWithoutLoadLabel` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillBodyOverLimit` (`packages/core/src/schemas/skills.ts:473`).
pub fn skill_body_over_limit(
    body: String,
    before: Option<String>,
    max_chars: f64,
) -> Result<bool, String> {
    let _ = (&body, &before, &max_chars);
    unimplemented!("port `skillBodyOverLimit` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillAgesAutomatically` (`packages/core/src/schemas/skills.ts:482`).
pub fn skill_ages_automatically(skill: serde_json::Value) -> Result<bool, String> {
    let _ = &skill;
    unimplemented!("port `skillAgesAutomatically` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillState` (`packages/core/src/schemas/skills.ts:487`).
pub fn skill_state(
    skill: serde_json::Value,
    usage: serde_json::Value,
    ageing: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&skill, &usage, &ageing);
    unimplemented!("port `skillState` from packages/core/src/schemas/skills.ts")
}

/// Port of `skillDueForArchive` (`packages/core/src/schemas/skills.ts:493`).
pub fn skill_due_for_archive(
    skill: serde_json::Value,
    usage: serde_json::Value,
    ageing: serde_json::Value,
) -> Result<bool, String> {
    let _ = (&skill, &usage, &ageing);
    unimplemented!("port `skillDueForArchive` from packages/core/src/schemas/skills.ts")
}

/// Port of `readSkillDraft` (`packages/core/src/schemas/skills.ts:635`).
pub fn read_skill_draft(draft: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &draft;
    unimplemented!("port `readSkillDraft` from packages/core/src/schemas/skills.ts")
}
