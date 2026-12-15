//! The Rust port of `packages/core/src/schemas/cliTools.ts`: the command-line tools an agent
//! can be told about (EO-818, EO-819).
//!
//! The schemas stay in TypeScript; these are the functions the file exports. Values are read
//! with JS semantics (`eo_js`), and strings are measured in UTF-16 code units as JS measures
//! them.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Value, json};

// recorded-literal: the constant CLI_TOOL_NAME_MAX from @eo/core
const CLI_TOOL_NAME_MAX: usize = 80;
// recorded-literal: the constant CLI_TOOL_DESCRIPTION_MAX from @eo/core
const CLI_TOOL_DESCRIPTION_MAX: usize = 500;

/// JS `\s` (and what `String.prototype.trim` strips), for one UTF-16 code unit.
fn ws(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(is_js_whitespace)
}

/// `String.prototype.trim`, on code units. (Copied from `rust/core-watch-rs`.)
fn trim_units(units: &[u16]) -> &[u16] {
    let start = units.iter().position(|u| !ws(*u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(*u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// `expr.trim()`: throws as JS does on anything that is not a string.
fn trimmed(value: &Js<'_>, expr: &str) -> Result<Vec<u16>, String> {
    match value.kind() {
        Kind::String(u) => Ok(trim_units(&u).to_vec()),
        Kind::Undefined => {
            Err("TypeError: Cannot read properties of undefined (reading 'trim')".into())
        }
        Kind::Null => Err("TypeError: Cannot read properties of null (reading 'trim')".into()),
        _ => Err(format!("TypeError: {expr}.trim is not a function")),
    }
}

/// A string of code units as a JSON value: a `$utf16` marker where it holds a lone surrogate.
fn units_value(units: &[u16]) -> Value {
    String::from_utf16(units).map_or_else(|_| json!({ "$utf16": units }), Value::String)
}

/// The problem with a command, on its code units.
fn command_problem(units: &[u16]) -> Option<String> {
    let command = String::from_utf16_lossy(units);
    if units.is_empty() {
        return Some("A command-line tool needs the command an agent types, like `gh`.".into());
    }
    if units.iter().any(|u| ws(*u)) {
        return Some(format!(
            "\"{command}\" has a space in it: enter only the program, like `gh`, not its arguments."
        ));
    }
    if units.iter().any(|u| *u < 0x20 || *u == 0x7f) {
        return Some("The command has a control character in it.".into());
    }
    let is = |i: usize, f: fn(u8) -> bool| {
        units
            .get(i)
            .and_then(|u| u8::try_from(*u).ok())
            .is_some_and(f)
    };
    let slash = |b: u8| b == b'/' || b == b'\\';
    let absolute = units.first() == Some(&u16::from(b'/'))
        || (is(0, |b| b.is_ascii_alphabetic()) && is(1, |b| b == b':') && is(2, slash));
    if !absolute && (0..units.len()).any(|i| is(i, slash)) {
        return Some(format!(
            "\"{command}\" is a relative path: enter the program's name, like `gh`, or its absolute path."
        ));
    }
    None
}

/// Port of `cliToolCommandProblem` (`packages/core/src/schemas/cliTools.ts:101`).
pub fn cli_tool_command_problem(command: String) -> Result<Value, String> {
    let problem = command_problem(&command.encode_utf16().collect::<Vec<_>>());
    Ok(problem.map_or(Value::Null, Value::String))
}

/// Port of `readCliToolDraft` (`packages/core/src/schemas/cliTools.ts:116`).
pub fn read_cli_tool_draft(draft: Value) -> Result<Value, String> {
    let draft = Js::of(&draft);
    let mut problems = Vec::new();
    let name = trimmed(&draft.get("name")?, "draft.name")?;
    let command = trimmed(&draft.get("command")?, "draft.command")?;
    let description = draft.get("description")?;
    let description = if description.is_nullish() {
        Vec::new()
    } else {
        trimmed(&description, "(draft.description ?? \"\")")?
    };

    if name.is_empty() {
        problems.push("A command-line tool needs a name.".to_owned());
    } else if name.len() > CLI_TOOL_NAME_MAX {
        problems.push(format!(
            "A name can be at most {CLI_TOOL_NAME_MAX} characters."
        ));
    }
    if let Some(problem) = command_problem(&command) {
        problems.push(problem);
    }
    if description.len() > CLI_TOOL_DESCRIPTION_MAX {
        problems.push(format!(
            "A description can be at most {CLI_TOOL_DESCRIPTION_MAX} characters."
        ));
    }
    Ok(if problems.is_empty() {
        json!({
            "ok": true,
            "name": units_value(&name),
            "command": units_value(&command),
            "description": units_value(&description),
        })
    } else {
        json!({ "ok": false, "problems": problems })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(command: &str) -> Option<String> {
        let problem = cli_tool_command_problem(command.into()).unwrap();
        problem.as_str().map(String::from)
    }

    #[test]
    fn commands_are_one_program() {
        assert_eq!(problem("gh"), None);
        assert_eq!(problem("/usr/bin/gh"), None);
        assert_eq!(problem("C:\\tools\\gh.exe"), None);
        assert!(problem("").is_some_and(|p| p.starts_with("A command-line tool needs")));
        assert!(problem("gh\u{feff}pr").is_some_and(|p| p.contains("has a space")));
        assert!(problem("a\u{1}").is_some_and(|p| p.contains("control character")));
        assert!(problem("bin/gh").is_some_and(|p| p.contains("relative path")));
        assert!(problem("ß:/x").is_some_and(|p| p.contains("relative path")));
    }

    #[test]
    fn drafts_trim_and_refuse() {
        let ok = read_cli_tool_draft(json!({ "name": " GitHub ", "command": " gh " })).unwrap();
        assert_eq!(
            ok,
            json!({ "ok": true, "name": "GitHub", "command": "gh", "description": "" })
        );
        let bad = read_cli_tool_draft(json!({ "name": "", "command": "gh" })).unwrap();
        assert_eq!(
            bad["problems"],
            json!(["A command-line tool needs a name."])
        );
        let err = read_cli_tool_draft(json!({ "name": "a", "command": "b", "description": 5 }));
        assert_eq!(
            err.unwrap_err(),
            "TypeError: (draft.description ?? \"\").trim is not a function"
        );
        assert!(read_cli_tool_draft(Value::Null).is_err());
    }
}
