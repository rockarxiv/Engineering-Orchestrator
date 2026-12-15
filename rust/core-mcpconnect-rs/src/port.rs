//! The Rust port of `packages/core/src/mcpConnect.ts`: the commands that connect an outside
//! client to EO's MCP host (EO-601). The token never appears in an argument EO writes, runs
//! or shows; it travels in an environment variable.
//!
//! Every argument is a string the recorded cases only ever pass as a string, so the
//! signatures stay primitive (rust/RULES.md).

#![forbid(unsafe_code)]

use serde_json::{Map, Value};

// recorded-literal: the constant MCP_HOST_SERVER_KEY from @eo/core
const MCP_HOST_SERVER_KEY: &str = "eo";
// recorded-literal: the constant MCP_TOKEN_VAR from @eo/core
const MCP_TOKEN_VAR: &str = "EO_MCP_TOKEN";
// recorded-literal: the constant MCP_REMOTE_HEADER_VAR from @eo/core
const MCP_REMOTE_HEADER_VAR: &str = "EO_MCP_HEADER";

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

/// Port of `claudeCodeAddArgs` (`packages/core/src/mcpConnect.ts:45`). `${…}` is literal.
pub fn claude_code_add_args(url: String) -> Result<Vec<String>, String> {
    let header = format!("Authorization: Bearer ${{{MCP_TOKEN_VAR}}}");
    #[rustfmt::skip]
    let args = strings(&["mcp", "add", "--scope", "user", "--transport", "http", MCP_HOST_SERVER_KEY, &url, "--header", &header]);
    Ok(args)
}

/// Port of `codexAddArgs` (`packages/core/src/mcpConnect.ts:49`).
pub fn codex_add_args(url: String) -> Result<Vec<String>, String> {
    #[rustfmt::skip]
    let args = strings(&["mcp", "add", MCP_HOST_SERVER_KEY, "--url", &url, "--bearer-token-env-var", MCP_TOKEN_VAR]);
    Ok(args)
}

/// Port of `mcpRemoteArgs` (`packages/core/src/mcpConnect.ts:54`). `${…}` is literal.
pub fn mcp_remote_args(url: String) -> Result<Vec<String>, String> {
    let header = format!("Authorization:${{{MCP_REMOTE_HEADER_VAR}}}");
    Ok(strings(&["-y", "mcp-remote", &url, "--header", &header]))
}

/// Port of `mcpRemoteEnv` (`packages/core/src/mcpConnect.ts:59`).
pub fn mcp_remote_env(token: String) -> Result<Value, String> {
    let mut env = Map::new();
    env.insert(
        MCP_REMOTE_HEADER_VAR.to_owned(),
        Value::String(format!("Bearer {token}")),
    );
    Ok(Value::Object(env))
}

/// `/^[A-Za-z0-9_@%+=:,./-]+$/`: ASCII only, and `$` without `m` matches only at the end.
fn is_shell_safe(argument: &str) -> bool {
    !argument.is_empty()
        && argument
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b))
}

fn quote(argument: &str) -> String {
    if is_shell_safe(argument) {
        argument.to_owned()
    } else {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }
}

/// Port of `shellQuote` (`packages/core/src/mcpConnect.ts:72`).
pub fn shell_quote(argument: String) -> Result<String, String> {
    Ok(quote(&argument))
}

fn command(cli: &str, args: &[String]) -> String {
    std::iter::once(cli)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Port of `shellCommand` (`packages/core/src/mcpConnect.ts:76`).
pub fn shell_command(cli: String, args: Vec<String>) -> Result<String, String> {
    Ok(command(&cli, &args))
}

/// The one line of these commands allowed to hold the token.
fn export_line(variable: &str, value: &str) -> String {
    format!("export {variable}={}", quote(value))
}

/// Port of `mcpConnectCommand` (`packages/core/src/mcpConnect.ts:95`).
pub fn mcp_connect_command(client: String, url: String, token: String) -> Result<String, String> {
    if client == "claude-code" {
        return Ok([
            command("claude", &claude_code_add_args(url)?),
            export_line(MCP_TOKEN_VAR, &token),
        ]
        .join("\n"));
    }
    if client == "codex" {
        return Ok([
            command("codex", &codex_add_args(url)?),
            export_line(MCP_TOKEN_VAR, &token),
        ]
        .join("\n"));
    }
    let header = format!("Bearer {token}");
    Ok([
        export_line(MCP_REMOTE_HEADER_VAR, &header),
        command("npx", &mcp_remote_args(url)?),
    ]
    .join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_what_a_shell_would_change() {
        assert_eq!(
            quote("http://127.0.0.1:4319/mcp"),
            "http://127.0.0.1:4319/mcp"
        );
        assert_eq!(quote(""), "''");
        assert_eq!(quote("it's"), "'it'\\''s'");
        assert_eq!(quote("abc\n"), "'abc\n'");
        assert_eq!(quote("é"), "'é'");
    }

    #[test]
    fn mcp_remote_sets_the_variable_first() {
        let out = mcp_connect_command("mcp-remote".into(), "u".into(), "t".into());
        assert_eq!(out, Ok("export EO_MCP_HEADER='Bearer t'\nnpx -y mcp-remote u --header 'Authorization:${EO_MCP_HEADER}'".to_owned()));
    }

    #[test]
    fn claude_code_header_is_literal() {
        let args = claude_code_add_args("u".into()).unwrap_or_default();
        assert_eq!(
            args.last().map(String::as_str),
            Some("Authorization: Bearer ${EO_MCP_TOKEN}")
        );
    }
}
