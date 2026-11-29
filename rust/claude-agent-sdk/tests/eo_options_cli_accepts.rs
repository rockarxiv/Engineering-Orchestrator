//! The real CLI parses the command lines this crate builds. Each is run as
//! `<cli> <args...> --version`: the CLI validates every option's value (choices such as
//! `--permission-mode`, `--thinking`, `--prompt-suggestions`, `--setting-sources`, `--effort`)
//! and then prints its version and exits. `--version` goes last because placed first it exits
//! before the others are checked. No session starts, no prompt is sent, no model is called.
//!
//! CLIs tried: those in `EO_CLAUDE_CLIS` (a `:`-separated list of paths), else `claude` on
//! `PATH`. With none available the test says so and passes.

use claude_agent_sdk_rs::types::mcp::McpStdioServerConfig;
use claude_agent_sdk_rs::{
    ClaudeAgentOptions, Effort, McpServerConfig, McpServers, PermissionMode, SandboxSettings,
    SdkPluginConfig, SettingSource, ThinkingConfig, ThinkingDisplay,
};
use serde_json::json;
use std::collections::HashMap;
use std::process::{Command, Stdio};

fn clis() -> Vec<String> {
    let listed: Vec<String> = std::env::var("EO_CLAUDE_CLIS")
        .unwrap_or_default()
        .split(':')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    if !listed.is_empty() {
        return listed;
    }
    let on_path = Command::new("claude")
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());
    if on_path {
        vec!["claude".to_string()]
    } else {
        vec![]
    }
}

fn configurations() -> Vec<(&'static str, ClaudeAgentOptions)> {
    let dir = std::env::temp_dir();
    let mut servers = HashMap::new();
    servers.insert(
        "eo".to_string(),
        McpServerConfig::Stdio(McpStdioServerConfig {
            command: "true".to_string(),
            always_load: Some(true),
            timeout: Some(10_000),
            ..Default::default()
        }),
    );
    let mut out = vec![
        (
            "agent turn",
            ClaudeAgentOptions::builder()
                .model("opus")
                .effort(Effort::High)
                .system_prompt("x")
                .permission_mode(PermissionMode::BypassPermissions)
                .allow_dangerously_skip_permissions(true)
                .allowed_tools(vec!["Read".to_string()])
                .disallowed_tools(vec!["WebFetch".to_string()])
                .resume("0190a2b4-7c6e-7d1a-9f00-1234567890ab")
                .fork_session(true)
                .output_format(json!({"type": "json_schema", "schema": {"type": "object"}}))
                .include_partial_messages(true)
                .max_budget_usd(1.5)
                .thinking(ThinkingConfig::adaptive_summarized())
                .prompt_suggestions(true)
                .mcp_servers(McpServers::Dict(servers))
                .plugins(vec![
                    SdkPluginConfig::local_without_mcp(&dir),
                    SdkPluginConfig::local(&dir),
                ])
                .setting_sources(vec![SettingSource::Project])
                .strict_mcp_config(true)
                .skills(vec!["review"])
                .build(),
        ),
        (
            "side call",
            ClaudeAgentOptions::builder()
                .tools(Vec::<String>::new())
                .setting_sources(vec![])
                .persist_session(false)
                .prompt_suggestions(false)
                .sandbox(SandboxSettings::builder().enabled(false).build())
                .thinking(ThinkingConfig::Disabled)
                .build(),
        ),
        (
            "budgeted thinking",
            ClaudeAgentOptions::builder()
                .thinking(ThinkingConfig::Enabled {
                    budget_tokens: Some(2048),
                    display: Some(ThinkingDisplay::Omitted),
                })
                .build(),
        ),
    ];
    for mode in [
        PermissionMode::Default,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::BypassPermissions,
        PermissionMode::DontAsk,
        PermissionMode::Auto,
    ] {
        out.push((
            "permission mode",
            ClaudeAgentOptions::builder().permission_mode(mode).build(),
        ));
    }
    for effort in [
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::Xhigh,
        Effort::Max,
    ] {
        out.push((
            "effort",
            ClaudeAgentOptions::builder().effort(effort).build(),
        ));
    }
    out
}

#[test]
fn the_cli_accepts_every_option_value() {
    let clis = clis();
    if clis.is_empty() {
        eprintln!("no Claude Code CLI found; set EO_CLAUDE_CLIS to check against one");
        return;
    }
    for cli in &clis {
        for (name, mut options) in configurations() {
            options.cli_path = Some(cli.into());
            let spawn = options.to_spawn_options().unwrap();
            let output = Command::new(&spawn.command)
                .args(&spawn.args)
                .arg("--version")
                .env_clear()
                .envs(&spawn.env)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{cli}: {name}: {stderr}\nargs: {:?}",
                spawn.args
            );
            assert!(stdout.contains("Claude Code"), "{cli}: {name}: {stdout}");
            let lower = stderr.to_lowercase();
            assert!(
                !lower.contains("error")
                    && !lower.contains("unknown")
                    && !lower.contains("invalid"),
                "{cli}: {name}: {stderr}\nargs: {:?}",
                spawn.args
            );
        }
    }
}

/// The check above can fail: a bad value is reported by the CLI.
#[test]
fn the_check_catches_a_bad_value() {
    let Some(cli) = clis().into_iter().next() else {
        return;
    };
    let mut options = ClaudeAgentOptions::builder().cli_path(&cli).build();
    options
        .extra_args
        .insert("thinking".to_string(), Some("bogus".to_string()));
    let spawn = options.to_spawn_options().unwrap();
    let output = Command::new(&spawn.command)
        .args(&spawn.args)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
}
