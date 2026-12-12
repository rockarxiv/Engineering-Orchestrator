//! The Rust port of the pure prompt sections in `apps/desktop/src/main/agentAttachments/`
//! (`cliToolsPrompt.ts` and `skillsPrompt.ts`). The rest of the directory does I/O or takes
//! functions and stays in TypeScript at the bridge.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::Value;

/// `list.length === 0`, then `list.map(..)` spread into an array literal: the receiver's
/// elements, or the error V8 gives for each kind of receiver that is not an array.
fn mapped_elements<'v>(list: &'v Js<'_>, name: &str) -> Result<Option<&'v [Value]>, String> {
    let length = list.get("length")?;
    if length.strict_eq(&Js::owned(Value::from(0))) {
        return Ok(None);
    }
    match list.kind() {
        Kind::Array(a) => Ok(Some(a)),
        _ => Err(format!(
            "TypeError: {name}.map is not a function or its return value is not iterable"
        )),
    }
}

/// `text.replace(/\s+/g, " ").trim()` on a value read from the input.
fn one_line_of(text: &Js<'_>) -> Result<String, String> {
    match text.kind() {
        Kind::Undefined | Kind::Null => {
            text.get("replace")?;
            Ok(String::new())
        }
        Kind::String(_) => Ok(collapse(&text.to_js_string())),
        _ => Err("TypeError: text.replace is not a function".into()),
    }
}

/// Every run of JS `\s` becomes one space, then the ends are trimmed.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        if is_js_whitespace(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out.trim_matches(is_js_whitespace).to_owned()
}

/// Port of `cliToolLine` (`cliToolsPrompt.ts:36`).
fn cli_tool_line(tool: &Js<'_>) -> Result<String, String> {
    let description = one_line_of(&tool.get("description")?)?;
    let command = tool.get("command")?.to_js_string();
    let described = if description.is_empty() {
        String::new()
    } else {
        format!(" — {description}")
    };
    let path = tool.get("path")?.to_js_string();
    Ok(format!("- `{command}`{described} (`{path}`)"))
}

fn tools_section(tools: &Js<'_>) -> Result<String, String> {
    let Some(tools) = mapped_elements(tools, "tools")? else {
        return Ok(String::new());
    };
    let mut lines: Vec<String> = [
        "## Command-line tools",
        "",
        "These command-line tools are installed on this machine.",
        "You may run them through your shell when they fit what you are doing:",
        "",
    ]
    .map(String::from)
    .to_vec();
    for tool in tools {
        lines.push(cli_tool_line(&Js::of(tool))?);
    }
    Ok(lines.join("\n"))
}

/// Port of `cliToolsPromptSection` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:19`).
pub fn cli_tools_prompt_section(tools: Value) -> Result<String, String> {
    tools_section(&Js::of(&tools))
}

/// Port of `openingPrompt` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:47`).
pub fn opening_prompt(
    context: String,
    skills_section: String,
    cli_tools: Value,
) -> Result<String, String> {
    let cli_tools = Js::of(&cli_tools);
    let empty = Value::Array(Vec::new());
    let tools = if cli_tools.is_nullish() {
        Js::of(&empty)
    } else {
        cli_tools
    };
    let section = tools_section(&tools)?;
    with_skills_section(with_skills_section(context, skills_section)?, section)
}

/// Port of `missingCliToolNotice` (`apps/desktop/src/main/agentAttachments/cliToolsPrompt.ts:56`).
pub fn missing_cli_tool_notice(tool: Value, agent_name: String) -> Result<String, String> {
    let tool = Js::of(&tool);
    let name = tool.get("name")?.to_js_string();
    let command = tool.get("command")?.to_js_string();
    Ok(format!(
        "The command-line tool {name} (`{command}`), attached to {agent_name}, was not found on this machine, so this run went ahead without it."
    ))
}

/// Port of `oneLine` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:29`).
pub fn one_line(text: String) -> Result<String, String> {
    Ok(collapse(&text))
}

/// Port of `skillsPromptSection` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:40`).
pub fn skills_prompt_section(offered: Value, how_to_open: String) -> Result<String, String> {
    let offered = Js::of(&offered);
    let Some(offered) = mapped_elements(&offered, "offered")? else {
        return Ok(String::new());
    };
    let mut lines: Vec<String> = [
        "## Skills",
        "",
        "EO has given you some skills.",
        "Here is what each one is for:",
        "",
    ]
    .map(String::from)
    .to_vec();
    for skill in offered {
        let skill = Js::of(skill);
        let name = skill.get("name")?.to_js_string();
        let description = one_line_of(&skill.get("description")?)?;
        lines.push(format!("- `{name}` — {description}"));
    }
    lines.push(String::new());
    lines.push(format!("Pick from those descriptions. {how_to_open}"));
    lines.push(
        "it may point you at other files in the same folder, which you read as it asks for them."
            .into(),
    );
    lines.push("Skip this entirely when none of them applies — they are here to be used when they fit, not to be read through first.".into());
    Ok(lines.join("\n"))
}

/// Port of `withSkillsSection` (`apps/desktop/src/main/agentAttachments/skillsPrompt.ts:61`).
pub fn with_skills_section(context: String, section: String) -> Result<String, String> {
    Ok(if section.is_empty() {
        context
    } else {
        format!("{context}\n\n{section}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_line_collapses_js_whitespace() {
        assert_eq!(
            one_line("  a\n\tb\u{FEFF}\u{3000}c  ".into()),
            Ok("a b c".into())
        );
        assert_eq!(one_line("a\u{85}b".into()), Ok("a\u{85}b".into()));
    }

    #[test]
    fn tool_lines_name_command_description_and_path() {
        let tools = json!([{ "command": "gh", "description": "Git\nHub", "path": "/bin/gh" },
            { "command": "jq", "description": " ", "path": "/bin/jq" }]);
        let section = cli_tools_prompt_section(tools).unwrap_or_default();
        assert!(section.ends_with("- `gh` — Git Hub (`/bin/gh`)\n- `jq` (`/bin/jq`)"));
        assert_eq!(cli_tools_prompt_section(json!([])), Ok(String::new()));
    }

    #[test]
    fn non_arrays_throw_as_v8_does() {
        assert!(
            cli_tools_prompt_section(json!(null)).is_err_and(|e| e.contains("reading 'length'"))
        );
        assert!(cli_tools_prompt_section(json!("x")).is_err_and(|e| e.contains("tools.map")));
        assert_eq!(cli_tools_prompt_section(json!("")), Ok(String::new()));
        assert!(
            skills_prompt_section(json!([{ "name": "a", "description": 1 }]), "h".into())
                .is_err_and(|e| e == "TypeError: text.replace is not a function")
        );
    }

    #[test]
    fn opening_prompt_treats_nullish_tools_as_none() {
        assert_eq!(
            opening_prompt("c".into(), String::new(), json!({ "$undefined": true })),
            Ok("c".into())
        );
        assert_eq!(
            missing_cli_tool_notice(json!(1), "A".into()).map(|s| s.len() > 10),
            Ok(true)
        );
    }
}
