//! The Rust port of `apps/desktop/src/main/agentAttachments/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `cliToolsPromptSection` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:19`).
pub fn cli_tools_prompt_section(tools: Vec<serde_json::Value>) -> Result<String, String> {
    let _ = &tools;
    unimplemented!(
        "port `cliToolsPromptSection` from apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts"
    )
}

/// Port of `openingPrompt` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:47`).
pub fn opening_prompt(
    context: String,
    skills_section: String,
    cli_tools: Option<Vec<serde_json::Value>>,
) -> Result<String, String> {
    let _ = (&context, &skills_section, &cli_tools);
    unimplemented!(
        "port `openingPrompt` from apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts"
    )
}

/// Port of `missingCliToolNotice` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:56`).
pub fn missing_cli_tool_notice(
    tool: serde_json::Value,
    agent_name: String,
) -> Result<String, String> {
    let _ = (&tool, &agent_name);
    unimplemented!(
        "port `missingCliToolNotice` from apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts"
    )
}

/// Port of `oneLine` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:29`).
pub fn one_line(text: String) -> Result<String, String> {
    let _ = &text;
    unimplemented!("port `oneLine` from apps/desktop/src/main/agentAttachments/skillsPrompt.ts")
}

/// Port of `skillsPromptSection` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:40`).
pub fn skills_prompt_section(
    offered: Vec<serde_json::Value>,
    how_to_open: String,
) -> Result<String, String> {
    let _ = (&offered, &how_to_open);
    unimplemented!(
        "port `skillsPromptSection` from apps/desktop/src/main/agentAttachments/skillsPrompt.ts"
    )
}

/// Port of `withSkillsSection` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:61`).
pub fn with_skills_section(context: String, section: String) -> Result<String, String> {
    let _ = (&context, &section);
    unimplemented!(
        "port `withSkillsSection` from apps/desktop/src/main/agentAttachments/skillsPrompt.ts"
    )
}
