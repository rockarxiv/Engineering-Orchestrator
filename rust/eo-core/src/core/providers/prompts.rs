//! `agentAttachments/skillsPrompt.ts` and `cliToolsPrompt.ts`: the Skills and Command-line tools
//! sections a turn's opening prompt carries, from the gated `desktop-agentattachments-rs` (CORE.md
//! rule 6: used, not rewritten).

use serde_json::Value;

use desktop_agentattachments_rs::port;

/// `oneLine(text)`.
pub fn one_line(text: &str) -> String {
    port::one_line(text.to_owned()).unwrap_or_default()
}

/// `skillsPromptSection(offered, howToOpen)`: `offered` is `[{ name, description }]`.
pub fn skills_prompt_section(offered: &Value, how_to_open: &str) -> String {
    port::skills_prompt_section(offered.clone(), how_to_open.to_owned()).unwrap_or_default()
}

/// `withSkillsSection(context, section)`.
pub fn with_skills_section(context: &str, section: &str) -> String {
    port::with_skills_section(context.to_owned(), section.to_owned()).unwrap_or_default()
}

/// `cliToolsPromptSection(tools)`: `tools` is `[{ command, description, path, … }]`.
pub fn cli_tools_prompt_section(tools: &Value) -> String {
    port::cli_tools_prompt_section(tools.clone()).unwrap_or_default()
}

/// `openingPrompt(context, skillsSection, cliTools)`.
pub fn opening_prompt(context: &str, skills_section: &str, cli_tools: Option<&Value>) -> String {
    port::opening_prompt(
        context.to_owned(),
        skills_section.to_owned(),
        cli_tools.cloned().unwrap_or(Value::Null),
    )
    .unwrap_or_default()
}

/// `missingCliToolNotice(tool, agentName)`.
pub fn missing_cli_tool_notice(tool: &Value, agent_name: &str) -> String {
    port::missing_cli_tool_notice(tool.clone(), agent_name.to_owned()).unwrap_or_default()
}
