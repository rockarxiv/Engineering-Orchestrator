//! The Rust port of `packages/core/src/skillFrontmatter.ts`: the YAML EO writes at the top of
//! a `SKILL.md` (EO-105). Generated, never parsed as YAML; `yamlUnquoted` reads back only a
//! scalar `yamlQuoted` wrote.
//!
//! `yamlQuoted` walks its value with `for...of`, so a string goes by code point and an array
//! by element (each element read as one "character"); `yamlUnquoted` indexes UTF-16 units.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::Value;

/// One step of `for (const character of value)`: the character and `codePointAt(0) ?? 0`.
fn characters(value: &Js<'_>) -> Result<Vec<(String, u32)>, String> {
    match value.kind() {
        Kind::String(u) => Ok(char::decode_utf16(u)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .map(|c| (String::from(c), u32::from(c)))
            .collect()),
        Kind::Array(items) => items
            .iter()
            .map(|item| {
                let item = Js::of(item);
                match item.kind() {
                    Kind::String(u) => {
                        let code = char::decode_utf16(u.iter().copied()).next().map_or(0, |c| {
                            c.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from)
                        });
                        Ok((String::from_utf16_lossy(&u), code))
                    }
                    Kind::Undefined | Kind::Null => Err(format!(
                        "TypeError: Cannot read properties of {} (reading 'codePointAt')",
                        item.to_js_string()
                    )),
                    _ => Err("TypeError: character.codePointAt is not a function".to_owned()),
                }
            })
            .collect(),
        _ => Err("TypeError: value is not iterable".to_owned()),
    }
}

fn quoted(value: &Js<'_>) -> Result<String, String> {
    let mut quoted = String::from('"');
    for (character, code) in characters(value)? {
        match character.as_str() {
            "\\" => quoted.push_str("\\\\"),
            "\"" => quoted.push_str("\\\""),
            "\n" => quoted.push_str("\\n"),
            "\r" => quoted.push_str("\\r"),
            "\t" => quoted.push_str("\\t"),
            // The rest of C0, plus DEL: `\xNN` is what a reader can recognise as deliberate.
            _ if code < 0x20 || code == 0x7f => quoted.push_str(&format!("\\x{code:02x}")),
            _ => quoted.push_str(&character),
        }
    }
    quoted.push('"');
    Ok(quoted)
}

/// Port of `yamlQuoted` (`packages/core/src/skillFrontmatter.ts:31`): always double-quoted,
/// with its escapes applied.
pub fn yaml_quoted(value: String) -> Result<String, String> {
    quoted(&Js::owned(Value::String(value)))
}

/// Port of `yamlUnquoted` (`packages/core/src/skillFrontmatter.ts:58`): only `yamlQuoted`'s
/// own escapes are understood.
pub fn yaml_unquoted(scalar: String) -> Result<Value, String> {
    Ok(unquoted(&scalar).map_or(Value::Null, Value::String))
}

fn unquoted(scalar: &str) -> Option<String> {
    let s: Vec<u16> = scalar.encode_utf16().collect();
    let quote = u16::from(b'"');
    if s.len() < 2 || s.first() != Some(&quote) || s.last() != Some(&quote) {
        return None;
    }
    let last = s.len() - 1;
    let mut text: Vec<u16> = Vec::with_capacity(s.len());
    let mut i = 1;
    while i < last {
        let character = s[i];
        if character == quote {
            return None;
        }
        if character != u16::from(b'\\') {
            text.push(character);
            i += 1;
            continue;
        }
        // An escape needs a character before the closing quote to escape.
        i += 1;
        if i >= last {
            return None;
        }
        let unescaped = match u8::try_from(s[i]).unwrap_or(0) {
            b'x' => {
                // `/^[0-9a-f]{2}$/i` without `u`: ASCII hex digits only.
                let hex = &s[(i + 1).min(s.len())..(i + 3).min(s.len())];
                let digits: Option<Vec<u32>> = hex
                    .iter()
                    .map(|&u| char::from_u32(u32::from(u)).and_then(|c| c.to_digit(16)))
                    .collect();
                let digits = digits.filter(|d| d.len() == 2)?;
                i += 2;
                #[expect(clippy::cast_possible_truncation, reason = "two hex digits fit a byte")]
                let code = (digits[0] * 16 + digits[1]) as u16;
                code
            }
            b'\\' => u16::from(b'\\'),
            b'"' => quote,
            b'n' => u16::from(b'\n'),
            b'r' => u16::from(b'\r'),
            b't' => u16::from(b'\t'),
            _ => return None,
        };
        text.push(unescaped);
        i += 1;
    }
    Some(String::from_utf16_lossy(&text))
}

fn frontmatter(skill: &Js<'_>) -> Result<String, String> {
    let mut lines = vec![
        "---".to_owned(),
        format!("name: {}", quoted(&skill.get("slug")?)?),
        format!("description: {}", quoted(&skill.get("description")?)?),
    ];
    if skill.get("disableModelInvocation")?.truthy() {
        lines.push("disable-model-invocation: true".to_owned());
    }
    lines.push("metadata:".to_owned());
    lines.push(format!("  display-name: {}", quoted(&skill.get("name")?)?));
    lines.push("---".to_owned());
    Ok(format!("{}\n", lines.join("\n")))
}

/// Port of `skillFrontmatter` (`packages/core/src/skillFrontmatter.ts:118`): `name` is the
/// slug; the display name goes under `metadata`.
pub fn skill_frontmatter(skill: Value) -> Result<String, String> {
    frontmatter(&Js::of(&skill))
}

/// Port of `renderSkillMarkdown` (`packages/core/src/skillFrontmatter.ts:135`): frontmatter,
/// a blank line, then the body as written with its trailing whitespace normalised.
pub fn render_skill_markdown(skill: Value) -> Result<String, String> {
    let skill = Js::of(&skill);
    let body = skill.get("body")?;
    let body = match body.kind() {
        Kind::String(u) => String::from_utf16_lossy(&u),
        Kind::Undefined | Kind::Null => {
            return Err(format!(
                "TypeError: Cannot read properties of {} (reading 'trimEnd')",
                body.to_js_string()
            ));
        }
        _ => return Err("TypeError: skill.body.trimEnd is not a function".to_owned()),
    };
    let body = body.trim_end_matches(is_js_whitespace);
    let head = frontmatter(&skill)?;
    Ok(if body.is_empty() {
        head
    } else {
        format!("{head}\n{body}\n")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quotes_and_reads_back() {
        let raw = "a\"b\\c\nd\u{1}\u{7f}é😀";
        let q = yaml_quoted(raw.into()).unwrap_or_default();
        assert_eq!(q, "\"a\\\"b\\\\c\\nd\\x01\\x7fé😀\"");
        assert_eq!(yaml_unquoted(q), Ok(json!(raw)));
        assert_eq!(yaml_unquoted("\"\\xFF\"".into()), Ok(json!("\u{ff}")));
        assert_eq!(yaml_unquoted("\"\\x\u{ff10}0\"".into()), Ok(Value::Null));
        assert_eq!(yaml_unquoted("\"\\\"".into()), Ok(Value::Null));
        assert_eq!(yaml_unquoted("\"\"\"".into()), Ok(Value::Null));
    }

    #[test]
    fn writes_the_file() {
        let skill = json!({ "slug": "s", "name": "N", "description": ["", "x"], "disableModelInvocation": 1, "body": "b \n\n" });
        let want = "---\nname: \"s\"\ndescription: \"\\x00x\"\ndisable-model-invocation: true\nmetadata:\n  display-name: \"N\"\n---\n\nb\n";
        assert_eq!(render_skill_markdown(skill), Ok(want.to_owned()));
        assert!(skill_frontmatter(json!({})).is_err());
    }
}
