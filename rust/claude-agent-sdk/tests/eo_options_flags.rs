//! Every option in EO-REQUIREMENTS.md's Options table, turned into the exact command line the
//! spawner is handed. Builds command lines only: no CLI is started.

use claude_agent_sdk_rs::types::mcp::{
    McpHttpServerConfig, McpSseServerConfig, McpStdioServerConfig, create_sdk_mcp_server,
};
use claude_agent_sdk_rs::{
    ClaudeAgentOptions, Effort, McpServerConfig, McpServers, McpServersDelivery, PermissionMode,
    SandboxSettings, SdkPluginConfig, SettingSource, Skills, SpawnOptions, SystemPrompt,
    SystemPromptPreset, ThinkingConfig, ThinkingDisplay, Tools,
};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;

const CLI: &str = "/opt/eo/claude";

fn base() -> ClaudeAgentOptions {
    ClaudeAgentOptions::builder().cli_path(CLI).build()
}

fn spawn(o: ClaudeAgentOptions) -> SpawnOptions {
    o.to_spawn_options().expect("spawn options")
}

/// The arguments an option adds: the full command line less the fixed
/// `--output-format stream-json --verbose` prefix, the `--input-format stream-json` suffix and
/// the empty system prompt every session without one gets.
fn added(o: ClaudeAgentOptions) -> Vec<String> {
    let args = spawn(o).args;
    assert_eq!(args[..3], ["--output-format", "stream-json", "--verbose"]);
    assert_eq!(args[args.len() - 2..], ["--input-format", "stream-json"]);
    let mut middle = args[3..args.len() - 2].to_vec();
    if middle.len() >= 2 && middle[0] == "--system-prompt" && middle[1].is_empty() {
        middle.drain(..2);
    }
    middle
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

// ---- cwd, model, systemPrompt, pathToClaudeCodeExecutable ----

#[test]
fn path_to_executable_is_the_command() {
    assert_eq!(spawn(base()).command, PathBuf::from(CLI));
}

#[test]
fn cwd_is_the_working_directory_not_an_argument() {
    let dir = std::env::temp_dir();
    let mut o = base();
    o.cwd = Some(dir.clone());
    let sp = spawn(o);
    assert_eq!(sp.cwd, Some(dir));
    assert!(!sp.has_flag("--cwd"));
}

#[test]
fn model() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .model("claude-opus-4-8")
        .build();
    assert_eq!(added(o), s(&["--model", "claude-opus-4-8"]));
}

#[test]
fn system_prompt_unset_is_empty_custom_prompt() {
    let args = spawn(base()).args;
    assert_eq!(args[3..5], ["--system-prompt", ""]);
}

#[test]
fn system_prompt_string_replaces_the_preset() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .system_prompt("You are EO's implementer.")
        .build();
    assert_eq!(
        added(o),
        s(&["--system-prompt", "You are EO's implementer."])
    );
}

#[test]
fn system_prompt_preset_with_append() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .system_prompt(SystemPrompt::Preset(SystemPromptPreset::with_append(
            "claude_code",
            "Be brief.",
        )))
        .build();
    assert_eq!(added(o), s(&["--append-system-prompt", "Be brief."]));
}

#[test]
fn system_prompt_preset_alone_is_the_cli_default() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .system_prompt(SystemPrompt::Preset(SystemPromptPreset::new("claude_code")))
        .build();
    let args = spawn(o).args;
    assert!(
        !args.iter().any(|a| a.contains("system-prompt")),
        "{args:?}"
    );
}

// ---- permissionMode, allowDangerouslySkipPermissions ----

#[test]
fn bypass_permissions_with_its_companion() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .permission_mode(PermissionMode::BypassPermissions)
        .allow_dangerously_skip_permissions(true)
        .build();
    assert_eq!(
        added(o),
        s(&[
            "--permission-mode",
            "bypassPermissions",
            "--allow-dangerously-skip-permissions"
        ])
    );
}

#[test]
fn every_permission_mode_spelling() {
    for (mode, flag) in [
        (PermissionMode::Default, "default"),
        (PermissionMode::AcceptEdits, "acceptEdits"),
        (PermissionMode::Plan, "plan"),
        (PermissionMode::BypassPermissions, "bypassPermissions"),
        (PermissionMode::DontAsk, "dontAsk"),
        (PermissionMode::Auto, "auto"),
    ] {
        let o = ClaudeAgentOptions::builder()
            .cli_path(CLI)
            .permission_mode(mode)
            .build();
        assert_eq!(added(o), s(&["--permission-mode", flag]));
    }
}

// ---- allowedTools, disallowedTools, tools ----

#[test]
fn allowed_and_disallowed_tools_are_comma_joined() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .allowed_tools(vec!["Read".to_string(), "mcp__eo".to_string()])
        .disallowed_tools(vec!["Bash(git push *)".to_string(), "WebFetch".to_string()])
        .build();
    assert_eq!(
        added(o),
        s(&[
            "--allowedTools",
            "Read,mcp__eo",
            "--disallowedTools",
            "Bash(git push *),WebFetch"
        ])
    );
}

#[test]
fn empty_tools_means_no_built_in_tools() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .tools(Vec::<String>::new())
        .build();
    assert_eq!(added(o), s(&["--tools", ""]));
}

#[test]
fn tools_list_and_preset() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .tools(["Read", "Grep"])
        .build();
    assert_eq!(added(o), s(&["--tools", "Read,Grep"]));
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .tools(Tools::Preset(
            claude_agent_sdk_rs::ToolsPreset::claude_code(),
        ))
        .build();
    assert_eq!(added(o), s(&["--tools", "default"]));
}

// ---- settingSources, settings, strictMcpConfig ----

#[test]
fn setting_sources_use_the_equals_form() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .setting_sources(vec![SettingSource::Project])
        .build();
    assert_eq!(added(o), s(&["--setting-sources=project"]));
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .setting_sources(vec![
            SettingSource::User,
            SettingSource::Project,
            SettingSource::Local,
        ])
        .build();
    assert_eq!(added(o), s(&["--setting-sources=user,project,local"]));
}

#[test]
fn empty_setting_sources_is_an_explicit_empty_list() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .setting_sources(vec![])
        .build();
    assert_eq!(added(o), s(&["--setting-sources="]));
}

#[test]
fn unset_setting_sources_pass_nothing() {
    assert!(!spawn(base()).has_flag("--setting-sources"));
}

#[test]
fn settings_json_or_path_pass_through() {
    let settings = json!({"env": {"A": "1"}}).to_string();
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .settings(settings.clone())
        .build();
    assert_eq!(added(o), vec!["--settings".to_string(), settings]);
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .settings("/etc/eo/settings.json")
        .build();
    assert_eq!(added(o), s(&["--settings", "/etc/eo/settings.json"]));
}

#[test]
fn strict_mcp_config() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .strict_mcp_config(true)
        .build();
    assert_eq!(added(o), s(&["--strict-mcp-config"]));
}

// ---- sandbox (merged into --settings) ----

#[test]
fn sandbox_alone_becomes_settings() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .sandbox(SandboxSettings::builder().enabled(true).build())
        .build();
    let sp = spawn(o);
    let value: serde_json::Value =
        serde_json::from_str(sp.flag_value("--settings").unwrap()).unwrap();
    assert_eq!(value, json!({"sandbox": {"enabled": true}}));
}

#[test]
fn sandbox_merges_into_inline_settings() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .settings(json!({"model": "x", "sandbox": {"old": 1}}).to_string())
        .sandbox(
            SandboxSettings::builder()
                .enabled(true)
                .excluded_commands(vec!["git".to_string()])
                .build(),
        )
        .build();
    let value: serde_json::Value =
        serde_json::from_str(spawn(o).flag_value("--settings").unwrap()).unwrap();
    assert_eq!(
        value,
        json!({"model": "x", "sandbox": {"enabled": true, "excludedCommands": ["git"]}})
    );
}

#[test]
fn sandbox_with_unreadable_settings_file_is_an_error() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .settings("/nonexistent/eo-settings.json")
        .sandbox(SandboxSettings::builder().enabled(true).build())
        .build();
    let err = o.to_spawn_options().unwrap_err().to_string();
    assert!(err.contains("Failed to load settings"), "{err}");
}

// ---- mcpServers (with alwaysLoad, timeout), mcpServersDelivery ----

fn eo_servers() -> HashMap<String, McpServerConfig> {
    let mut servers = HashMap::new();
    servers.insert(
        "eo".to_string(),
        McpServerConfig::Stdio(McpStdioServerConfig {
            command: "/opt/eo/node".to_string(),
            args: Some(vec!["eo-mcp.js".to_string()]),
            env: Some([("EO_RUN".to_string(), "r1".to_string())].into()),
            always_load: Some(true),
            ..Default::default()
        }),
    );
    servers.insert(
        "remote".to_string(),
        McpServerConfig::Http(McpHttpServerConfig {
            url: "https://mcp.example/mcp".to_string(),
            headers: Some([("X-Key".to_string(), "k".to_string())].into()),
            always_load: Some(false),
            timeout: Some(30_000),
        }),
    );
    servers.insert(
        "events".to_string(),
        McpServerConfig::Sse(McpSseServerConfig {
            url: "https://mcp.example/sse".to_string(),
            ..Default::default()
        }),
    );
    servers
}

#[test]
fn mcp_servers_go_in_one_mcp_config_flag_with_always_load() {
    let mut o = base();
    o.mcp_servers = McpServers::Dict(eo_servers());
    let a = added(o);
    assert_eq!(a.len(), 2);
    assert_eq!(a[0], "--mcp-config");
    let config: serde_json::Value = serde_json::from_str(&a[1]).unwrap();
    assert_eq!(
        config,
        json!({"mcpServers": {
            "eo": {
                "type": "stdio",
                "command": "/opt/eo/node",
                "args": ["eo-mcp.js"],
                "env": {"EO_RUN": "r1"},
                "alwaysLoad": true
            },
            "remote": {
                "type": "http",
                "url": "https://mcp.example/mcp",
                "headers": {"X-Key": "k"},
                "timeout": 30000,
                "alwaysLoad": false
            },
            "events": {"type": "sse", "url": "https://mcp.example/sse"}
        }})
    );
}

#[test]
fn sdk_servers_are_named_without_their_instance() {
    let mut servers = HashMap::new();
    servers.insert(
        "tools".to_string(),
        McpServerConfig::Sdk(create_sdk_mcp_server("tools", "1.0.0", vec![])),
    );
    let mut o = base();
    o.mcp_servers = McpServers::Dict(servers);
    let config: serde_json::Value =
        serde_json::from_str(spawn(o).flag_value("--mcp-config").unwrap()).unwrap();
    assert_eq!(
        config,
        json!({"mcpServers": {"tools": {"type": "sdk", "name": "tools"}}})
    );
}

#[test]
fn mcp_servers_delivery_argv_is_the_default() {
    let mut a = base();
    a.mcp_servers = McpServers::Dict(eo_servers());
    let mut b = base();
    b.mcp_servers = McpServers::Dict(eo_servers());
    b.mcp_servers_delivery = Some(McpServersDelivery::Argv);
    assert_eq!(spawn(a).args, spawn(b).args);
}

#[test]
fn mcp_servers_delivery_initialize_is_refused_not_dropped() {
    let mut o = base();
    o.mcp_servers = McpServers::Dict(eo_servers());
    o.mcp_servers_delivery = Some(McpServersDelivery::Initialize);
    let err = o.to_spawn_options().unwrap_err().to_string();
    assert!(err.contains("Initialize"), "{err}");
}

#[test]
fn empty_mcp_servers_pass_nothing() {
    let mut o = base();
    o.mcp_servers = McpServers::Dict(HashMap::new());
    assert!(!spawn(o).has_flag("--mcp-config"));
}

// ---- plugins with skipMcpDiscovery ----

#[test]
fn plugins_with_and_without_mcp_discovery() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .plugins(vec![
            SdkPluginConfig::local("/eo/tools-a"),
            SdkPluginConfig::local_without_mcp("/eo/tools-b"),
        ])
        .build();
    assert_eq!(
        added(o),
        s(&[
            "--plugin-dir",
            "/eo/tools-a",
            "--plugin-dir-no-mcp=/eo/tools-b"
        ])
    );
}

// ---- skills ----

#[test]
fn skills_all_adds_the_skill_tool_once() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .allowed_tools(vec!["Skill".to_string()])
        .skills(Skills::All)
        .build();
    assert_eq!(added(o), s(&["--allowedTools", "Skill"]));
}

#[test]
fn skills_list_adds_a_rule_per_skill_after_allowed_tools() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .allowed_tools(vec!["Read".to_string()])
        .skills(vec!["pdf", "eo:review"])
        .build();
    assert_eq!(
        added(o),
        s(&["--allowedTools", "Read,Skill(pdf),Skill(eo:review)"])
    );
}

#[test]
fn empty_skills_list_adds_nothing_and_does_not_default_setting_sources() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .skills(Vec::<String>::new())
        .build();
    assert_eq!(added(o), Vec::<String>::new());
}

#[test]
fn invalid_skill_name_is_an_error() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .skills(vec!["a,b"])
        .build();
    assert!(o.to_spawn_options().is_err());
}

// ---- extraArgs ----

#[test]
fn extra_args_in_key_order_with_dash_values_bound_by_equals() {
    let mut o = base();
    o.extra_args = [
        (
            "mcp-config".to_string(),
            Some("/eo/dir/.mcp.json".to_string()),
        ),
        ("debug-to-stderr".to_string(), None),
        ("weird".to_string(), Some("-x".to_string())),
    ]
    .into();
    assert_eq!(
        added(o),
        s(&[
            "--debug-to-stderr",
            "--mcp-config",
            "/eo/dir/.mcp.json",
            "--weird=-x"
        ])
    );
}

// ---- resume, forkSession ----

#[test]
fn resume_uses_the_equals_form() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .resume("0190a2b4-7c6e-7d1a-9f00-1234567890ab")
        .build();
    assert_eq!(
        added(o),
        s(&["--resume=0190a2b4-7c6e-7d1a-9f00-1234567890ab"])
    );
    // A dash-leading value stays bound to --resume.
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .resume("--dangerously-skip-permissions")
        .build();
    assert_eq!(added(o), s(&["--resume=--dangerously-skip-permissions"]));
}

#[test]
fn resume_and_fork() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .resume("s1")
        .fork_session(true)
        .build();
    assert_eq!(added(o), s(&["--resume=s1", "--fork-session"]));
}

// ---- outputFormat, includePartialMessages, maxBudgetUsd ----

#[test]
fn output_format_json_schema() {
    let schema = json!({"type": "object", "properties": {"verdict": {"type": "string"}}});
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .output_format(json!({"type": "json_schema", "schema": schema}))
        .build();
    let a = added(o);
    assert_eq!(a[0], "--json-schema");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&a[1]).unwrap(),
        schema
    );
    assert_eq!(a.len(), 2);
}

#[test]
fn include_partial_messages() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .include_partial_messages(true)
        .build();
    assert_eq!(added(o), s(&["--include-partial-messages"]));
}

#[test]
fn max_budget_usd() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .max_budget_usd(0.01)
        .build();
    assert_eq!(added(o), s(&["--max-budget-usd", "0.01"]));
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .max_budget_usd(2.5)
        .build();
    assert_eq!(added(o), s(&["--max-budget-usd", "2.5"]));
}

// ---- effort ----

#[test]
fn every_effort_level() {
    for (effort, flag) in [
        (Effort::Low, "low"),
        (Effort::Medium, "medium"),
        (Effort::High, "high"),
        (Effort::Xhigh, "xhigh"),
        (Effort::Max, "max"),
    ] {
        let o = ClaudeAgentOptions::builder()
            .cli_path(CLI)
            .effort(effort)
            .build();
        assert_eq!(added(o), s(&["--effort", flag]));
    }
}

// ---- thinking (incl. display) ----

#[test]
fn thinking_adaptive_summarized() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .thinking(ThinkingConfig::adaptive_summarized())
        .build();
    assert_eq!(
        added(o),
        s(&["--thinking", "adaptive", "--thinking-display", "summarized"])
    );
}

#[test]
fn thinking_variants() {
    let cases: Vec<(ThinkingConfig, Vec<String>)> = vec![
        (ThinkingConfig::adaptive(), s(&["--thinking", "adaptive"])),
        (ThinkingConfig::Disabled, s(&["--thinking", "disabled"])),
        (
            ThinkingConfig::Enabled {
                budget_tokens: Some(4096),
                display: Some(ThinkingDisplay::Omitted),
            },
            s(&[
                "--max-thinking-tokens",
                "4096",
                "--thinking-display",
                "omitted",
            ]),
        ),
        (
            ThinkingConfig::Enabled {
                budget_tokens: None,
                display: None,
            },
            s(&["--thinking", "adaptive"]),
        ),
    ];
    for (thinking, expected) in cases {
        let o = ClaudeAgentOptions::builder()
            .cli_path(CLI)
            .thinking(thinking)
            .build();
        assert_eq!(added(o), expected, "{thinking:?}");
    }
}

#[test]
fn thinking_wins_over_max_thinking_tokens() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .max_thinking_tokens(1000)
        .thinking(ThinkingConfig::Disabled)
        .build();
    assert_eq!(added(o), s(&["--thinking", "disabled"]));
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .max_thinking_tokens(1000)
        .build();
    assert_eq!(added(o), s(&["--max-thinking-tokens", "1000"]));
}

#[test]
fn thinking_config_has_the_ts_shape() {
    assert_eq!(
        serde_json::to_value(ThinkingConfig::adaptive_summarized()).unwrap(),
        json!({"type": "adaptive", "display": "summarized"})
    );
    let t: ThinkingConfig =
        serde_json::from_value(json!({"type": "enabled", "budgetTokens": 10})).unwrap();
    assert_eq!(
        t,
        ThinkingConfig::Enabled {
            budget_tokens: Some(10),
            display: None
        }
    );
}

// ---- promptSuggestions, persistSession ----

#[test]
fn prompt_suggestions_on_and_off() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .prompt_suggestions(true)
        .build();
    assert_eq!(added(o), s(&["--prompt-suggestions=true"]));
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .prompt_suggestions(false)
        .build();
    assert_eq!(added(o), s(&["--prompt-suggestions=false"]));
    assert!(!spawn(base()).has_flag("--prompt-suggestions"));
}

#[test]
fn persist_session_false() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .persist_session(false)
        .build();
    assert_eq!(added(o), s(&["--no-session-persistence"]));
    assert!(!spawn(base()).has_flag("--no-session-persistence"));
}

// ---- hooks: the control protocol's, never a flag ----

#[test]
fn hooks_add_no_arguments() {
    use claude_agent_sdk_rs::{HookEvent, HookMatcher};
    let mut hooks = HashMap::new();
    hooks.insert(
        HookEvent::PreToolUse,
        vec![HookMatcher::builder().hooks(vec![]).build()],
    );
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .hooks(hooks)
        .build();
    assert_eq!(added(o), Vec::<String>::new());
}

// ---- the configurations EO actually builds ----

/// `buildOptions` in claude.ts for an agent turn with EO's servers and a tool directory.
#[test]
fn eo_agent_turn_exact_command_line() {
    let mut servers = HashMap::new();
    servers.insert(
        "eo".to_string(),
        McpServerConfig::Stdio(McpStdioServerConfig {
            command: "/opt/eo/node".to_string(),
            args: Some(vec!["eo-mcp.js".to_string()]),
            always_load: Some(true),
            ..Default::default()
        }),
    );
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .cwd(std::env::temp_dir())
        .model("opus")
        .effort(Effort::High)
        .system_prompt("Instructions.")
        .permission_mode(PermissionMode::BypassPermissions)
        .allow_dangerously_skip_permissions(true)
        .allowed_tools(vec!["Read".to_string(), "mcp__eo".to_string()])
        .resume("s1")
        .output_format(json!({"type": "json_schema", "schema": {"type": "object"}}))
        .include_partial_messages(true)
        .max_budget_usd(1.5)
        .thinking(ThinkingConfig::adaptive_summarized())
        .prompt_suggestions(true)
        .mcp_servers(McpServers::Dict(servers))
        .mcp_servers_delivery(McpServersDelivery::Argv)
        .plugins(vec![SdkPluginConfig::local_without_mcp("/eo/tooldir")])
        .extra_args(
            [(
                "mcp-config".to_string(),
                Some("/eo/tooldir/.mcp.json".to_string()),
            )]
            .into(),
        )
        .setting_sources(vec![SettingSource::Project])
        .strict_mcp_config(true)
        .skills(vec!["review"])
        .build();
    let config = json!({"mcpServers": {"eo": {
        "type": "stdio", "command": "/opt/eo/node", "args": ["eo-mcp.js"], "alwaysLoad": true
    }}})
    .to_string();
    assert_eq!(
        spawn(o).args,
        s(&[
            "--output-format",
            "stream-json",
            "--verbose",
            "--system-prompt",
            "Instructions.",
            "--allowedTools",
            "Read,mcp__eo,Skill(review)",
            "--max-budget-usd",
            "1.5",
            "--model",
            "opus",
            "--permission-mode",
            "bypassPermissions",
            "--allow-dangerously-skip-permissions",
            "--resume=s1",
            "--mcp-config",
            &config,
            "--include-partial-messages",
            "--strict-mcp-config",
            "--setting-sources=project",
            "--plugin-dir-no-mcp=/eo/tooldir",
            "--mcp-config",
            "/eo/tooldir/.mcp.json",
            "--thinking",
            "adaptive",
            "--thinking-display",
            "summarized",
            "--effort",
            "high",
            "--json-schema",
            "{\"type\":\"object\"}",
            "--prompt-suggestions=true",
            "--input-format",
            "stream-json",
        ])
    );
}

/// `buildSideCallOptions` in claude.ts.
#[test]
fn eo_side_call_exact_command_line() {
    let o = ClaudeAgentOptions::builder()
        .cli_path(CLI)
        .model("haiku")
        .system_prompt("Answer.")
        .tools(Vec::<String>::new())
        .setting_sources(vec![])
        .strict_mcp_config(true)
        .skills(Vec::<String>::new())
        .persist_session(false)
        .output_format(json!({"type": "json_schema", "schema": {"type": "object"}}))
        .permission_mode(PermissionMode::BypassPermissions)
        .allow_dangerously_skip_permissions(true)
        .max_budget_usd(0.05)
        .include_partial_messages(true)
        .build();
    assert_eq!(
        spawn(o).args,
        s(&[
            "--output-format",
            "stream-json",
            "--verbose",
            "--system-prompt",
            "Answer.",
            "--tools",
            "",
            "--max-budget-usd",
            "0.05",
            "--model",
            "haiku",
            "--permission-mode",
            "bypassPermissions",
            "--allow-dangerously-skip-permissions",
            "--include-partial-messages",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--setting-sources=",
            "--json-schema",
            "{\"type\":\"object\"}",
            "--input-format",
            "stream-json",
        ])
    );
}
