//! The Rust port of `packages/core/src/deprecations.ts`: the names EO renamed but does not
//! own the callers of, and what a person is told about them.
//!
//! The two runtime-built regexes are fixed-shape scans over ASCII classes, so they are written
//! out by hand here: the same matches, no regex engine.

#![forbid(unsafe_code)]

use eo_js::{is_js_whitespace, string_to_number};
use serde_json::{Value, json};

// recorded-literal: the constant EO_TOOL_PREFIX from @eo/core
const EO_TOOL_PREFIX: &str = "mcp__eo__";
// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// The release the aliases below stop resolving after.
pub const ALIAS_RETIREMENT_VERSION: &str = "0.1";

/// One name a caller registered against, the name to use instead, and the server.
type DeprecatedToolName = (&'static str, &'static str, &'static str);

/// Every tool name that is an alias, and what it is an alias for, in the catalog's order.
pub const DEPRECATED_TOOL_NAMES: [DeprecatedToolName; 11] = [
    ("ticket_detail", "item_detail", "eo"),
    ("tickets_list", "items_list", "eo_host"),
    ("tickets_list_archived", "items_list_archived", "eo_host"),
    ("ticket_get", "item_get", "eo_host"),
    ("work_submit_ticket", "work_submit_item", "eo_host"),
    ("ticket_update", "item_update", "eo_host"),
    ("ticket_move", "item_move", "eo_host"),
    ("ticket_hold", "item_hold", "eo_host"),
    ("ticket_resume", "item_resume", "eo_host"),
    ("ticket_archive", "item_archive", "eo_host"),
    ("ticket_delete", "item_delete", "eo_host"),
];

/// The module host methods a module may still call.
pub const DEPRECATED_MODULE_CONTEXT_METHODS: [DeprecatedToolName; 2] = [
    ("ctx.ticket", "ctx.item", "eo"),
    ("ctx.ticketByKey", "ctx.itemByKey", "eo"),
];

fn entry_value(&(deprecated, replacement, server): &DeprecatedToolName) -> Value {
    json!({ "deprecated": deprecated, "replacement": replacement, "server": server })
}

/// Port of `deprecationNotice` (`packages/core/src/deprecations.ts:120`).
pub fn deprecation_notice(replacement: String) -> Result<String, String> {
    Ok(format!(
        "Deprecated: use {replacement}; retired after v{ALIAS_RETIREMENT_VERSION}."
    ))
}

fn replacement_of(name: &str) -> Option<&'static str> {
    DEPRECATED_TOOL_NAMES
        .iter()
        .find(|entry| entry.0 == name)
        .map(|entry| entry.1)
}

fn deprecated_of(replacement: &str) -> Option<&'static str> {
    DEPRECATED_TOOL_NAMES
        .iter()
        .find(|entry| entry.1 == replacement)
        .map(|entry| entry.0)
}

/// Port of `replacementToolName` (`packages/core/src/deprecations.ts:125`).
pub fn replacement_tool_name(name: String) -> Result<Value, String> {
    Ok(replacement_of(&name).map_or(Value::Null, Value::from))
}

/// Port of `deprecatedToolName` (`packages/core/src/deprecations.ts:130`).
pub fn deprecated_tool_name(replacement: String) -> Result<Value, String> {
    Ok(deprecated_of(&replacement).map_or(Value::Null, Value::from))
}

/// Port of `canonicalToolName` (`packages/core/src/deprecations.ts:154`).
pub fn canonical_tool_name(name: String) -> Result<String, String> {
    Ok(replacement_of(&name).map_or(name, str::to_owned))
}

/// Port of `deprecatedToolNamesIn` (`packages/core/src/deprecations.ts:167`).
pub fn deprecated_tool_names_in(names: Vec<String>) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    for name in &names {
        if let Some((_, bare)) = eo_tool_in(name)
            && replacement_of(bare).is_some()
            && !found.iter().any(|seen| seen == bare)
        {
            found.push(bare.to_owned());
        }
    }
    Ok(found)
}

/// Port of `withAliasedToolNames` (`packages/core/src/deprecations.ts:213`).
pub fn with_aliased_tool_names(names: Vec<String>) -> Result<Vec<String>, String> {
    let mut out = names.clone();
    for name in &names {
        let Some((prefix, bare)) = eo_tool_in(name) else {
            continue;
        };
        let Some(twin) = replacement_of(bare).or_else(|| deprecated_of(bare)) else {
            continue;
        };
        let spelled = format!("{prefix}{twin}");
        if !out.contains(&spelled) {
            out.push(spelled);
        }
    }
    Ok(out)
}

/// Port of `eoToolIn` (`packages/core/src/deprecations.ts:241`): the prefix and the bare tool.
fn eo_tool_in(name: &str) -> Option<(String, &str)> {
    let admin = format!("mcp__{ADMIN_MCP_SERVER_NAME}__");
    for prefix in ["", EO_TOOL_PREFIX, admin.as_str()] {
        let Some(bare) = name.strip_prefix(prefix) else {
            continue;
        };
        if !bare.is_empty() && !bare.contains("__") {
            return Some((prefix.to_owned(), bare));
        }
    }
    None
}

/// Port of `aliasNotice` (`packages/core/src/deprecations.ts:278`).
pub fn alias_notice(subject: String, retired: bool) -> Result<String, String> {
    Ok(if retired {
        format!("uses ticket_* names · this {subject} will stop working on update")
    } else {
        format!("uses ticket_* names · retired after v{ALIAS_RETIREMENT_VERSION}")
    })
}

/// `/^v?(\d+)\.(\d+)/.exec(text.trim())` as two numbers.
fn parse_version(text: &str) -> Option<(f64, f64)> {
    let text = text.trim_matches(is_js_whitespace);
    let text = text.strip_prefix('v').unwrap_or(text);
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let major = digits(text);
    let rest = text[major..].strip_prefix('.')?;
    let minor = digits(rest);
    if major == 0 || minor == 0 {
        return None;
    }
    Some((
        string_to_number(&text[..major]),
        string_to_number(&rest[..minor]),
    ))
}

/// Port of `aliasRetirementReached` (`packages/core/src/deprecations.ts:297`).
pub fn alias_retirement_reached(version: String) -> Result<bool, String> {
    let (Some(current), Some(retirement)) = (
        parse_version(&version),
        parse_version(ALIAS_RETIREMENT_VERSION),
    ) else {
        return Ok(false);
    };
    Ok(current.0 > retirement.0 || (current.0 == retirement.0 && current.1 >= retirement.1))
}

/// Whether the byte is in a lookaround's ASCII class (`[A-Za-z0-9_]` plus `extra`).
fn in_class(byte: Option<&u8>, extra: &[u8]) -> bool {
    byte.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || extra.contains(b))
}

/// Port of `mentionPattern(name).test(text)` (`packages/core/src/deprecations.ts:319`):
/// `(?<![A-Za-z0-9_])(?:mcp__eo__|mcp__eo_admin__)?NAME(?![A-Za-z0-9_])`.
fn mentions(text: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    let admin = format!("mcp__{ADMIN_MCP_SERVER_NAME}__");
    let starts_clear = |at: usize| at == 0 || !in_class(bytes.get(at - 1), b"");
    text.match_indices(name).any(|(at, _)| {
        !in_class(bytes.get(at + name.len()), b"")
            && (starts_clear(at)
                || [EO_TOOL_PREFIX, admin.as_str()]
                    .iter()
                    .any(|prefix| text[..at].ends_with(prefix) && starts_clear(at - prefix.len())))
    })
}

/// Port of `deprecatedToolsNamedIn` (`packages/core/src/deprecations.ts:335`).
pub fn deprecated_tools_named_in(text: String) -> Result<Vec<Value>, String> {
    Ok(DEPRECATED_TOOL_NAMES
        .iter()
        .filter(|entry| mentions(&text, entry.0))
        .map(entry_value)
        .collect())
}

/// `rest` with leading JS `\s` removed.
fn skip_space(rest: &str) -> &str {
    rest.trim_start_matches(is_js_whitespace)
}

/// `(?<![A-Za-z0-9_$.])ctx\s*\.\s*METHOD\s*\(`.test(code).
fn calls(code: &str, method: &str) -> bool {
    let bytes = code.as_bytes();
    code.match_indices("ctx").any(|(at, _)| {
        if at > 0 && in_class(bytes.get(at - 1), b"$.") {
            return false;
        }
        skip_space(&code[at + 3..])
            .strip_prefix('.')
            .map(skip_space)
            .and_then(|rest| rest.strip_prefix(method))
            .map(skip_space)
            .is_some_and(|rest| rest.starts_with('('))
    })
}

/// Port of `deprecatedContextMethodsCalledIn` (`packages/core/src/deprecations.ts:353`).
pub fn deprecated_context_methods_called_in(code: String) -> Result<Vec<Value>, String> {
    Ok(DEPRECATED_MODULE_CONTEXT_METHODS
        .iter()
        .filter(|entry| calls(&code, &entry.0["ctx.".len()..]))
        .map(entry_value)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn names_map_both_ways() {
        assert_eq!(
            canonical_tool_name("ticket_get".into()).unwrap(),
            "item_get"
        );
        assert_eq!(canonical_tool_name("other".into()).unwrap(), "other");
        assert_eq!(
            deprecated_tool_name("item_move".into()).unwrap(),
            json!("ticket_move")
        );
        assert_eq!(
            with_aliased_tool_names(strs(&[
                "mcp__eo__ticket_detail",
                "item_get",
                "mcp__x__ticket_get"
            ]))
            .unwrap(),
            strs(&[
                "mcp__eo__ticket_detail",
                "item_get",
                "mcp__x__ticket_get",
                "mcp__eo__item_detail",
                "ticket_get"
            ])
        );
        assert_eq!(
            deprecated_tool_names_in(strs(&[
                "mcp__eo_admin__ticket_get",
                "ticket_get",
                "mcp__eo__a__ticket_get"
            ]))
            .unwrap(),
            strs(&["ticket_get"])
        );
    }

    #[test]
    fn versions() {
        assert!(alias_retirement_reached(" v0.1.3 ".into()).unwrap());
        assert!(alias_retirement_reached("1.0".into()).unwrap());
        assert!(!alias_retirement_reached("0.0.0".into()).unwrap());
        assert!(!alias_retirement_reached("v.1".into()).unwrap());
        assert!(!alias_retirement_reached("".into()).unwrap());
    }

    #[test]
    fn scans() {
        let found = |t: &str| deprecated_tools_named_in(t.into()).unwrap().len();
        assert_eq!(found("call mcp__eo__ticket_detail now"), 1);
        assert_eq!(found("my_ticket_detail_helper"), 0);
        assert_eq!(found("xmcp__eo__ticket_get"), 0);
        assert_eq!(found("ticket_get, tickets_list_archived"), 2);
        let called = |c: &str| {
            deprecated_context_methods_called_in(c.into())
                .unwrap()
                .len()
        };
        assert_eq!(called("await ctx . ticket\u{a0}(1)"), 1);
        assert_eq!(called("ctx.ticketByKey(k)"), 1);
        assert_eq!(called("x.ctx.ticket(1) // ctx.ticket"), 0);
        assert_eq!(called("ctxctx.ticket(1)"), 0);
    }
}
