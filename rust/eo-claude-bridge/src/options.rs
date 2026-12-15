//! The TypeScript SDK's `Options`, as EO sends them in `start`, turned into the Rust SDK's
//! `ClaudeAgentOptions`.
//!
//! Every key EO passes is translated or refused. A key this file does not know, a value of the
//! wrong shape, or a nested key the TypeScript SDK would read and this file would not, is an
//! error: an option is never dropped. `null` is read as the key being absent, as the
//! TypeScript SDK reads it.

use std::collections::HashMap;
use std::path::PathBuf;

use claude_agent_sdk_rs::{
    ClaudeAgentOptions, CliDialect, Effort, McpServers, McpServersDelivery, PermissionMode,
    SdkPluginConfig, SettingSource, Skills, SystemPrompt, SystemPromptPreset, ThinkingConfig,
    ThinkingDisplay, Tools, ToolsPreset, merge_sandbox_typescript,
};
use serde_json::{Map, Number, Value};

/// Who the CLI is told is driving it (`CLAUDE_CODE_ENTRYPOINT`), unless the query's environment
/// already says. The CLI knows `sdk-ts`, `sdk-py` and `sdk-cli` as SDK hosts and changes what it
/// does for them (tool set, prompts, settings hints, feature gates); an unknown value such as
/// `sdk-rs` would make it treat this host as something else. The bridge speaks the TypeScript
/// SDK's protocol to the CLI, so it says `sdk-ts`. `CLAUDE_AGENT_SDK_VERSION` is left to the Rust
/// SDK, which names its own version (it reaches the CLI's User-Agent and telemetry).
pub const ENTRYPOINT: &str = "sdk-ts";

/// The keys of `options.hooks`, after the adapter replaced each function list by its length.
#[derive(Debug, Clone, PartialEq)]
pub struct MatcherPlan {
    pub matcher: Option<String>,
    pub timeout: Option<Number>,
    pub callbacks: usize,
}

/// `options.hooks` as the bridge registers it: events in the order EO listed them.
pub type HookPlan = Vec<(String, Vec<MatcherPlan>)>;

type Fail = String;

fn wrong(key: &str, expected: &str, value: &Value) -> Fail {
    format!("option {key}: expected {expected}, got {value}")
}

fn string(key: &str, value: &Value) -> Result<String, Fail> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| wrong(key, "a string", value))
}

fn boolean(key: &str, value: &Value) -> Result<bool, Fail> {
    value
        .as_bool()
        .ok_or_else(|| wrong(key, "a boolean", value))
}

fn strings(key: &str, value: &Value) -> Result<Vec<String>, Fail> {
    value
        .as_array()
        .ok_or_else(|| wrong(key, "an array of strings", value))?
        .iter()
        .map(|item| string(key, item))
        .collect()
}

fn object<'a>(key: &str, value: &'a Value) -> Result<&'a Map<String, Value>, Fail> {
    value
        .as_object()
        .ok_or_else(|| wrong(key, "an object", value))
}

/// Refuse any key of `value` outside `known`.
fn only(key: &str, value: &Map<String, Value>, known: &[&str]) -> Result<(), Fail> {
    match value.keys().find(|k| !known.contains(&k.as_str())) {
        Some(unknown) => Err(format!(
            "option {key}: the bridge does not translate the key {unknown:?}"
        )),
        None => Ok(()),
    }
}

/// `options` (everything but `env`, `abortController`, `spawnClaudeCodeProcess`, `hooks` and
/// `stderr`) as `ClaudeAgentOptions`, with `env` as the CLI's whole environment.
pub fn translate(
    options: &Map<String, Value>,
    mut env: HashMap<String, String>,
) -> Result<ClaudeAgentOptions, Fail> {
    let mut out = ClaudeAgentOptions {
        cli_dialect: CliDialect::TypeScript,
        // The TypeScript SDK runs no `<cli> --version` before it starts the CLI.
        skip_version_check: true,
        ..ClaudeAgentOptions::default()
    };
    let mut settings: Option<String> = None;
    let mut sandbox: Option<Map<String, Value>> = None;

    for (key, value) in options {
        if value.is_null() {
            continue;
        }
        let k = key.as_str();
        match k {
            "cwd" => out.cwd = Some(PathBuf::from(string(k, value)?)),
            "pathToClaudeCodeExecutable" => out.cli_path = Some(PathBuf::from(string(k, value)?)),
            "model" => out.model = Some(string(k, value)?),
            "resume" => out.resume = Some(string(k, value)?),
            "allowedTools" => out.allowed_tools = strings(k, value)?,
            "allowDangerouslySkipPermissions" => {
                out.allow_dangerously_skip_permissions = boolean(k, value)?
            }
            "includePartialMessages" => out.include_partial_messages = boolean(k, value)?,
            "strictMcpConfig" => out.strict_mcp_config = boolean(k, value)?,
            "forkSession" => out.fork_session = boolean(k, value)?,
            "persistSession" => out.persist_session = boolean(k, value)?,
            "promptSuggestions" => out.prompt_suggestions = Some(boolean(k, value)?),
            "permissionMode" => out.permission_mode = Some(permission_mode(value)?),
            "effort" => out.effort = Some(effort(value)?),
            "maxBudgetUsd" => {
                out.max_budget_usd =
                    Some(value.as_f64().ok_or_else(|| wrong(k, "a number", value))?)
            }
            "maxTurns" => {
                let turns = value
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| wrong(k, "a whole number of turns", value))?;
                out.max_turns = Some(turns);
            }
            "settingSources" => {
                out.setting_sources = Some(
                    strings(k, value)?
                        .iter()
                        .map(|s| setting_source(s))
                        .collect::<Result<_, _>>()?,
                )
            }
            "skills" => out.skills = Some(skills(value)?),
            "tools" => out.tools = Some(tools(value)?),
            "systemPrompt" => out.system_prompt = Some(system_prompt(value)?),
            "thinking" => out.thinking = Some(thinking(value)?),
            "outputFormat" => {
                let format = object(k, value)?;
                only(k, format, &["type", "schema"])?;
                out.output_format = Some(value.clone());
            }
            "mcpServers" => out.mcp_servers = mcp_servers(value)?,
            "mcpServersDelivery" => match value.as_str() {
                Some("argv") => out.mcp_servers_delivery = Some(McpServersDelivery::Argv),
                _ => {
                    return Err(format!(
                        "option mcpServersDelivery: only \"argv\" is supported by the bridge, got {value}"
                    ));
                }
            },
            "plugins" => out.plugins = plugins(value)?,
            "extraArgs" => out.extra_args = extra_args(value)?,
            "settings" => {
                settings = Some(match value {
                    Value::String(text) => text.clone(),
                    Value::Object(_) => value.to_string(),
                    other => return Err(wrong(k, "an object or a string", other)),
                })
            }
            "sandbox" => sandbox = Some(object(k, value)?.clone()),
            other => {
                return Err(format!(
                    "option {other} is not supported by the bridge (it would be dropped)"
                ));
            }
        }
    }

    // The TypeScript SDK merges `sandbox` into the settings object it passes as `--settings`.
    // The Rust SDK's typed sandbox cannot carry every key EO sets (`filesystem`,
    // `failIfUnavailable`), so the bridge merges the JSON itself, by the same rules.
    out.settings = match sandbox {
        Some(sandbox) => Some(
            merge_sandbox_typescript(settings.as_deref(), &sandbox).map_err(|e| match e {
                claude_agent_sdk_rs::ClaudeError::InvalidConfig(message) => message,
                other => other.to_string(),
            })?,
        ),
        None => settings,
    };

    env.entry("CLAUDE_CODE_ENTRYPOINT".to_string())
        .or_insert_with(|| ENTRYPOINT.to_string());
    out.env = Some(env);
    Ok(out)
}

fn permission_mode(value: &Value) -> Result<PermissionMode, Fail> {
    Ok(match value.as_str() {
        Some("default") => PermissionMode::Default,
        Some("acceptEdits") => PermissionMode::AcceptEdits,
        Some("plan") => PermissionMode::Plan,
        Some("bypassPermissions") => PermissionMode::BypassPermissions,
        Some("dontAsk") => PermissionMode::DontAsk,
        Some("auto") => PermissionMode::Auto,
        _ => return Err(wrong("permissionMode", "a permission mode", value)),
    })
}

fn effort(value: &Value) -> Result<Effort, Fail> {
    Ok(match value.as_str() {
        Some("low") => Effort::Low,
        Some("medium") => Effort::Medium,
        Some("high") => Effort::High,
        Some("xhigh") => Effort::Xhigh,
        Some("max") => Effort::Max,
        _ => return Err(wrong("effort", "an effort level", value)),
    })
}

fn setting_source(name: &str) -> Result<SettingSource, Fail> {
    Ok(match name {
        "user" => SettingSource::User,
        "project" => SettingSource::Project,
        "local" => SettingSource::Local,
        other => return Err(format!("option settingSources: unknown source {other:?}")),
    })
}

fn skills(value: &Value) -> Result<Skills, Fail> {
    match value {
        Value::String(all) if all == "all" => Ok(Skills::All),
        Value::Array(_) => Ok(Skills::List(strings("skills", value)?)),
        other => Err(wrong("skills", "\"all\" or an array of names", other)),
    }
}

fn tools(value: &Value) -> Result<Tools, Fail> {
    match value {
        Value::Array(_) => Ok(Tools::List(strings("tools", value)?)),
        Value::Object(preset) => {
            only("tools", preset, &["type", "preset"])?;
            match (preset.get("type"), preset.get("preset")) {
                (Some(Value::String(t)), Some(Value::String(p)))
                    if t == "preset" && p == "claude_code" =>
                {
                    Ok(Tools::Preset(ToolsPreset::claude_code()))
                }
                _ => Err(wrong(
                    "tools",
                    "{type: \"preset\", preset: \"claude_code\"}",
                    value,
                )),
            }
        }
        other => Err(wrong("tools", "an array of names or the preset", other)),
    }
}

fn system_prompt(value: &Value) -> Result<SystemPrompt, Fail> {
    match value {
        Value::String(text) => Ok(SystemPrompt::Text(text.clone())),
        Value::Object(preset) => {
            only("systemPrompt", preset, &["type", "preset", "append"])?;
            if preset.get("type").and_then(Value::as_str) != Some("preset") {
                return Err(wrong("systemPrompt", "a string or a preset", value));
            }
            let name = preset
                .get("preset")
                .and_then(Value::as_str)
                .ok_or_else(|| wrong("systemPrompt.preset", "a string", value))?;
            Ok(SystemPrompt::Preset(match preset.get("append") {
                None | Some(Value::Null) => SystemPromptPreset::new(name),
                Some(append) => {
                    SystemPromptPreset::with_append(name, string("systemPrompt.append", append)?)
                }
            }))
        }
        other => Err(wrong("systemPrompt", "a string or a preset", other)),
    }
}

fn thinking(value: &Value) -> Result<ThinkingConfig, Fail> {
    let config = object("thinking", value)?;
    only("thinking", config, &["type", "display", "budgetTokens"])?;
    let display = match config.get("display") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) if d == "summarized" => Some(ThinkingDisplay::Summarized),
        Some(Value::String(d)) if d == "omitted" => Some(ThinkingDisplay::Omitted),
        Some(other) => return Err(wrong("thinking.display", "summarized or omitted", other)),
    };
    let budget = match config.get("budgetTokens") {
        None | Some(Value::Null) => None,
        Some(n) => Some(
            n.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| wrong("thinking.budgetTokens", "a whole number", n))?,
        ),
    };
    match config.get("type").and_then(Value::as_str) {
        Some("adaptive") if budget.is_none() => Ok(ThinkingConfig::Adaptive { display }),
        Some("enabled") => Ok(ThinkingConfig::Enabled {
            budget_tokens: budget,
            display,
        }),
        Some("disabled") if budget.is_none() && display.is_none() => Ok(ThinkingConfig::Disabled),
        _ => Err(wrong(
            "thinking",
            "an adaptive, enabled or disabled thinking config",
            value,
        )),
    }
}

/// The servers pass through as EO wrote them, as the TypeScript SDK passes them.
fn mcp_servers(value: &Value) -> Result<McpServers, Fail> {
    let servers = object("mcpServers", value)?;
    for (name, server) in servers {
        let server = object(&format!("mcpServers.{name}"), server)?;
        if server.get("type").and_then(Value::as_str) == Some("sdk") {
            return Err(format!(
                "option mcpServers.{name}: an in-process (sdk) MCP server cannot cross the bridge"
            ));
        }
    }
    Ok(McpServers::Json(servers.clone()))
}

fn plugins(value: &Value) -> Result<Vec<SdkPluginConfig>, Fail> {
    value
        .as_array()
        .ok_or_else(|| wrong("plugins", "an array", value))?
        .iter()
        .map(|plugin| {
            let config = object("plugins[]", plugin)?;
            only("plugins[]", config, &["type", "path", "skipMcpDiscovery"])?;
            if config.get("type").and_then(Value::as_str) != Some("local") {
                return Err(wrong("plugins[].type", "\"local\"", plugin));
            }
            let path = string("plugins[].path", config.get("path").unwrap_or(&Value::Null))?;
            let skip_mcp_discovery = match config.get("skipMcpDiscovery") {
                None | Some(Value::Null) => false,
                Some(skip) => boolean("plugins[].skipMcpDiscovery", skip)?,
            };
            Ok(SdkPluginConfig::Local {
                path: PathBuf::from(path),
                skip_mcp_discovery,
            })
        })
        .collect()
}

fn extra_args(value: &Value) -> Result<HashMap<String, Option<String>>, Fail> {
    object("extraArgs", value)?
        .iter()
        .map(|(flag, arg)| match arg {
            Value::Null => Ok((flag.clone(), None)),
            Value::String(text) => Ok((flag.clone(), Some(text.clone()))),
            other => Err(wrong(
                &format!("extraArgs.{flag}"),
                "a string or null",
                other,
            )),
        })
        .collect()
}

/// `start.hooks`: `{event: [{matcher?, timeout?, callbacks: n}]}`, events in EO's order.
pub fn hook_plan(hooks: Option<&Value>) -> Result<Option<HookPlan>, Fail> {
    let Some(hooks) = hooks.filter(|h| !h.is_null()) else {
        return Ok(None);
    };
    let mut plan = Vec::new();
    for (event, matchers) in object("hooks", hooks)? {
        let matchers = matchers
            .as_array()
            .ok_or_else(|| wrong(&format!("hooks.{event}"), "an array", matchers))?;
        let mut planned = Vec::new();
        for matcher in matchers {
            let key = format!("hooks.{event}[]");
            let fields = object(&key, matcher)?;
            only(&key, fields, &["matcher", "timeout", "callbacks"])?;
            let pattern = match fields.get("matcher") {
                None | Some(Value::Null) => None,
                Some(m) => Some(string(&format!("{key}.matcher"), m)?),
            };
            let timeout = match fields.get("timeout") {
                None | Some(Value::Null) => None,
                Some(Value::Number(n)) => Some(n.clone()),
                Some(other) => return Err(wrong(&format!("{key}.timeout"), "a number", other)),
            };
            let callbacks = fields
                .get("callbacks")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| wrong(&format!("{key}.callbacks"), "a count", matcher))?;
            planned.push(MatcherPlan {
                matcher: pattern,
                timeout,
                callbacks,
            });
        }
        plan.push((event.clone(), planned));
    }
    Ok(Some(plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    fn args(value: Value) -> Vec<String> {
        let mut options = translate(&options(value), HashMap::new()).unwrap();
        options.cli_path = Some(PathBuf::from("/opt/claude"));
        // As in the bridge, a spawner starts the CLI (so `cwd` is not checked here).
        options.spawn_claude_code_process = Some(std::sync::Arc::new(
            |_: claude_agent_sdk_rs::SpawnOptions| -> std::io::Result<claude_agent_sdk_rs::SpawnedProcess> {
                Err(std::io::Error::other("not started in a test"))
            },
        ));
        options.to_spawn_options().unwrap().args
    }

    #[test]
    fn a_corpus_agent_turn_is_the_typescript_command_line() {
        let got = args(json!({
            "cwd": "/tmp/wt", "permissionMode": "bypassPermissions",
            "allowDangerouslySkipPermissions": true, "resume": "thr-persisted",
            "includePartialMessages": true,
            "mcpServers": {"repo": {"type": "stdio", "command": "/opt/eo/index-tool", "args": ["serve", "--mcp"], "alwaysLoad": true}},
            "mcpServersDelivery": "argv",
            "plugins": [{"type": "local", "path": "/tmp/p/plugin", "skipMcpDiscovery": true}],
            "extraArgs": {"mcp-config": "/tmp/p/plugin/.mcp.json"},
            "settingSources": ["project"], "strictMcpConfig": true, "skills": ["eo-attachments:house-style"],
            "settings": {"enabledPlugins": {"cc-plugin-privacy@builtin": false}},
            "systemPrompt": "You are the implementer.", "model": "claude-opus-5",
            "thinking": {"type": "adaptive", "display": "summarized"}, "effort": "high",
            "maxBudgetUsd": 0.5, "tools": [], "persistSession": false, "allowedTools": ["Read"],
            "sandbox": {"enabled": true, "filesystem": {"allowWrite": ["/tmp/wt"]}}
        }));
        assert_eq!(
            got,
            [
                "--output-format",
                "stream-json",
                "--verbose",
                "--input-format",
                "stream-json",
                "--thinking=adaptive",
                "--thinking-display=summarized",
                "--effort=high",
                "--max-budget-usd=0.5",
                "--model=claude-opus-5",
                "--resume=thr-persisted",
                "--allowedTools=Read,Skill(eo-attachments:house-style)",
                "--tools=",
                "--mcp-config",
                r#"{"mcpServers":{"repo":{"type":"stdio","command":"/opt/eo/index-tool","args":["serve","--mcp"],"alwaysLoad":true}}}"#,
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-mode=bypassPermissions",
                "--allow-dangerously-skip-permissions",
                "--include-partial-messages",
                "--plugin-dir-no-mcp=/tmp/p/plugin",
                "--no-session-persistence",
                "--mcp-config",
                "/tmp/p/plugin/.mcp.json",
                "--settings",
                r#"{"enabledPlugins":{"cc-plugin-privacy@builtin":false},"sandbox":{"enabled":true,"filesystem":{"allowWrite":["/tmp/wt"]},"failIfUnavailable":true}}"#,
            ]
        );
    }

    #[test]
    fn max_turns_and_fork_session_take_their_places() {
        let got = args(json!({"maxTurns": 1, "forkSession": true, "resume": "r", "model": "m"}));
        assert_eq!(
            &got[5..],
            ["--max-turns=1", "--model=m", "--resume=r", "--fork-session"]
        );
    }

    #[test]
    fn system_prompt_and_suggestions_are_not_flags() {
        let got = args(json!({"systemPrompt": "x", "promptSuggestions": true}));
        assert_eq!(got.len(), 5, "{got:?}");
    }

    #[test]
    fn the_environment_is_replaced_and_says_sdk_ts() {
        let env = HashMap::from([("PATH".to_string(), "/bin".to_string())]);
        let mut options = translate(&Map::new(), env).unwrap();
        options.cli_path = Some(PathBuf::from("/opt/claude"));
        let spawned = options.to_spawn_options().unwrap();
        assert_eq!(spawned.env["PATH"], "/bin");
        assert_eq!(spawned.env["CLAUDE_CODE_ENTRYPOINT"], "sdk-ts");
        assert_eq!(spawned.env["CLAUDE_CODE_SDK_READS_SESSION_STATE"], "1");
        assert!(spawned.env.contains_key("CLAUDE_AGENT_SDK_VERSION"));
        assert!(!spawned.env.contains_key("HOME"));
    }

    #[test]
    fn an_entrypoint_the_environment_names_is_kept() {
        let env = HashMap::from([("CLAUDE_CODE_ENTRYPOINT".to_string(), "mine".to_string())]);
        let options = translate(&Map::new(), env).unwrap();
        assert_eq!(options.env.unwrap()["CLAUDE_CODE_ENTRYPOINT"], "mine");
    }

    #[test]
    fn sandbox_merges_as_the_typescript_sdk_merges() {
        let merged = |v: Value| translate(&options(v), HashMap::new()).map(|o| o.settings);
        assert_eq!(
            merged(json!({"sandbox": {"enabled": true}}))
                .unwrap()
                .unwrap(),
            r#"{"sandbox":{"enabled":true,"failIfUnavailable":true}}"#
        );
        assert_eq!(
            merged(
                json!({"settings": {"sandbox": {"x": 1}, "b": 2}, "sandbox": {"enabled": true}})
            )
            .unwrap()
            .unwrap(),
            r#"{"sandbox":{"x":1,"enabled":true,"failIfUnavailable":true},"b":2}"#
        );
        assert_eq!(
            merged(json!({"sandbox": {"failIfUnavailable": false, "enabled": true}, "settings": "{\"a\":1}"}))
                .unwrap()
                .unwrap(),
            r#"{"a":1,"sandbox":{"failIfUnavailable":false,"enabled":true}}"#
        );
        assert_eq!(
            merged(json!({"sandbox": {"enabled": false}}))
                .unwrap()
                .unwrap(),
            r#"{"sandbox":{"enabled":false}}"#
        );
        assert!(
            merged(json!({"settings": "/x/settings.json", "sandbox": {"enabled": true}}))
                .unwrap_err()
                .starts_with("Cannot use both a settings file path and the sandbox option")
        );
        assert_eq!(
            merged(json!({"settings": "/x/settings.json"}))
                .unwrap()
                .unwrap(),
            "/x/settings.json"
        );
    }

    #[test]
    fn every_option_is_translated_or_refused() {
        for bad in [
            json!({"canUseTool": {"$fn": "0"}}),
            json!({"disallowedTools": ["Bash"]}),
            json!({"mcpServersDelivery": "initialize"}),
            json!({"mcpServers": {"inproc": {"type": "sdk", "name": "inproc"}}}),
            json!({"systemPrompt": {"type": "preset", "preset": "claude_code", "excludeDynamicSections": true}}),
            json!({"systemPrompt": ["a"]}),
            json!({"thinking": {"type": "adaptive", "effort": "x"}}),
            json!({"plugins": [{"type": "local", "path": "/p", "extra": 1}]}),
            json!({"permissionMode": "sideways"}),
            json!({"maxTurns": -1}),
            json!({"model": 3}),
            json!({"extraArgs": {"x": 1}}),
        ] {
            assert!(
                translate(&options(bad.clone()), HashMap::new()).is_err(),
                "{bad} was accepted"
            );
        }
    }

    #[test]
    fn null_is_absent() {
        let options = translate(
            &options(json!({"model": null, "resume": null})),
            HashMap::new(),
        )
        .unwrap();
        assert!(options.model.is_none() && options.resume.is_none());
    }

    #[test]
    fn presets_and_lists() {
        let o = translate(
            &options(json!({
                "systemPrompt": {"type": "preset", "preset": "claude_code", "append": "More."},
                "tools": {"type": "preset", "preset": "claude_code"},
                "skills": "all",
                "thinking": {"type": "enabled", "budgetTokens": 7},
                "settingSources": [],
                "effort": "max",
                "permissionMode": "plan",
            })),
            HashMap::new(),
        )
        .unwrap();
        assert!(
            matches!(o.system_prompt, Some(SystemPrompt::Preset(ref p)) if p.append.as_deref() == Some("More."))
        );
        assert!(matches!(o.tools, Some(Tools::Preset(_))));
        assert_eq!(o.skills, Some(Skills::All));
        assert_eq!(
            o.thinking,
            Some(ThinkingConfig::Enabled {
                budget_tokens: Some(7),
                display: None
            })
        );
        assert_eq!(o.setting_sources, Some(vec![]));
        assert_eq!(o.effort, Some(Effort::Max));
        assert_eq!(o.permission_mode, Some(PermissionMode::Plan));
    }

    #[test]
    fn hooks_keep_eo_order_and_count_callbacks() {
        let plan = hook_plan(Some(&json!({
            "PreToolUse": [{"callbacks": 1, "timeout": 30}, {"matcher": "Bash", "callbacks": 2}],
            "PostToolUse": [{"matcher": "X", "callbacks": 1}],
            "Stop": [],
        })))
        .unwrap()
        .unwrap();
        assert_eq!(
            plan.iter().map(|(e, _)| e.as_str()).collect::<Vec<_>>(),
            ["PreToolUse", "PostToolUse", "Stop"]
        );
        assert_eq!(
            plan[0].1,
            [
                MatcherPlan {
                    matcher: None,
                    timeout: Some(30.into()),
                    callbacks: 1
                },
                MatcherPlan {
                    matcher: Some("Bash".into()),
                    timeout: None,
                    callbacks: 2
                }
            ]
        );
        assert_eq!(hook_plan(None).unwrap(), None);
        assert_eq!(hook_plan(Some(&json!({}))).unwrap(), Some(vec![]));
        assert!(hook_plan(Some(&json!({"PreToolUse": [{"callbacks": 1, "foo": 1}]}))).is_err());
    }
}
