//! The Rust port of `packages/core/src/skill-write-tools.ts`: the tools the learning review
//! writes skills with (EO-718).
//!
//! Only `skillToolNotServed` is a function; the schemas stay in TypeScript, where zod is.

#![forbid(unsafe_code)]

/// Port of `skillToolNotServed` (`packages/core/src/skill-write-tools.ts:41`): why a skill tool
/// is refused on a turn that is not a learning review (EO-732).
pub fn skill_tool_not_served(tool: String) -> Result<String, String> {
    Ok(format!(
        "Only a learning review may write skills, so EO serves {tool} to no other turn, and nothing was read or written."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_tool() {
        let said = skill_tool_not_served("skill_patch".to_owned()).unwrap_or_default();
        assert!(said.contains("EO serves skill_patch to no other turn"));
        assert!(said.starts_with("Only a learning review"));
    }
}
