//! `buildOptions`, `applyAttachments`, `buildSideCallOptions` and `warmKeyOf` (claude.ts): the
//! TypeScript SDK's `Options` for a turn, as JSON, built exactly as the TypeScript adapter builds
//! them. The local query hands them to the bridge's translation, so the CLI is spawned with what
//! it would have been; the test seam hands them to Node, where a proof reads them as it reads the
//! TypeScript adapter's.

use serde_json::{Map, Number, Value, json};

use super::compat::{self, Env, Sources};
use crate::attachments;
use crate::node::NodeContext;

pub const EO_SERVER_NAME: &str = "eo";
const ALWAYS_LOAD_EO_SERVERS: bool = true;
const SEARCH_TOOL_MATCHER: &str = "Bash|Grep|Glob";
pub const CLAUDE_ANSWER_TOOL: &str = "StructuredOutput";
const MEMORY_READ_TOOL: &str = "mcp__eo__memory_read";

/// What a turn's `PreToolUse` hooks are, in the order the options list them.
#[derive(Debug, Clone)]
pub enum Hook {
    /// EO-165: the broad-search nudge, judged by the caller and delivered here.
    SearchNudge { root: String },
    /// EO-732: only some calls may be made.
    Refusals {
        eo_tools: Vec<String>,
        repository_server: Option<String>,
        answers: bool,
    },
    /// EO-926: the work fence.
    Fence { fence: Value },
}

#[derive(Debug, Clone)]
pub struct HookEntry {
    pub matcher: Option<String>,
    pub hook: Hook,
}

/// The options, and the hooks that are functions in the TypeScript and closures here.
#[derive(Debug, Clone)]
pub struct Built {
    pub options: Map<String, Value>,
    pub hooks: Vec<HookEntry>,
}

pub fn env_of(options: &Map<String, Value>) -> Env {
    options
        .get("env")
        .and_then(Value::as_object)
        .map(|env| {
            env.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// What the adapter brings to every turn (`ClaudeAdapter`).
#[derive(Default)]
pub struct Adapter<'a> {
    pub config: Option<&'a Value>,
    pub enable_comment_tool: bool,
    pub executable_path: Option<&'a str>,
    pub eo_mcp: Option<&'a Value>,
    pub api_key: Option<&'a str>,
    /// The attached servers' values, then the turn's admin bearer over them.
    pub attachment_env: Option<Map<String, Value>>,
    pub withheld: Vec<String>,
    pub search_nudge: bool,
}

/// One turn's own facts (`ClaudeTurn`), read off the options Node sent.
pub struct Turn<'a> {
    pub cwd: String,
    pub opts: &'a Map<String, Value>,
    pub resume: Option<String>,
    /// Whether this turn is a description (`describeSession`), which takes only some fields.
    pub describing: bool,
}

impl Turn<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.opts.get(key).filter(|v| !v.is_null())
    }
    fn str(&self, key: &str) -> Option<&str> {
        self.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }
    fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool) == Some(true)
    }
}

fn config_str<'a>(config: Option<&'a Value>, key: &str) -> Option<&'a str> {
    config
        .and_then(|c| c.get(key))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn config_allowed(config: Option<&Value>) -> Option<Vec<String>> {
    let list = config?.get("allowedTools")?.as_array()?;
    let names: Vec<String> = list
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| crate::text::js_string(v))
        })
        .collect();
    Some(core_deprecations_rs::port::with_aliased_tool_names(names).unwrap_or_default())
}

pub fn inherits_ambient(config: Option<&Value>) -> bool {
    config
        .and_then(|c| c.get("inheritAmbientConfig"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// `stripSchemaDialect`.
pub fn strip_schema_dialect(schema: &Value) -> Value {
    match schema.as_object() {
        Some(object) if object.contains_key("$schema") => Value::Object(
            object
                .iter()
                .filter(|(k, _)| *k != "$schema")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => schema.clone(),
    }
}

fn number(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        // An integer-valued double, written as JavaScript writes it.
        #[allow(clippy::cast_possible_truncation)]
        return json!(f as i64);
    }
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

/// `Math.max(0.01, cents / 100)`.
fn budget_usd(cents: &Value) -> Value {
    let cents = cents.as_f64().unwrap_or(0.0);
    number((cents / 100.0).max(0.01))
}

/// `eoMcpLaunch` (`mcp/serviceConfig.ts`): EO's own stdio service for this turn.
fn eo_mcp_launch(
    eo_mcp: &Value,
    enable_comment_tool: bool,
    turn: &Turn<'_>,
    node: &NodeContext,
) -> Map<String, Value> {
    let text = |key: &str| {
        eo_mcp
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let on = |key: &str| eo_mcp.get(key).and_then(Value::as_bool) == Some(true);
    let mut env = Map::new();
    env.insert("ELECTRON_RUN_AS_NODE".into(), json!("1"));
    if let Some(db) = text("dbPath") {
        env.insert("EO_MCP_DB_PATH".into(), json!(db));
    }
    if let Some(root) = text("runtimeRoot") {
        env.insert("EO_MCP_RUNTIME_ROOT".into(), json!(root));
    }
    let bit = |b: bool| json!(if b { "1" } else { "0" });
    env.insert("EO_MCP_COMMENT_ENABLED".into(), bit(enable_comment_tool));
    env.insert("EO_MCP_CONFIG_ENABLED".into(), bit(on("enableConfigTools")));
    env.insert(
        "EO_MCP_FULL_THREAD_ENABLED".into(),
        bit(on("enableFullThread")),
    );
    env.insert(
        "EO_MCP_MEMORY_NOTE_ENABLED".into(),
        bit(on("enableMemoryNote")),
    );
    if let Some(attach) = turn.get("attachFrom") {
        env.insert(
            "EO_MCP_RUN_ID".into(),
            json!(crate::text::js_string(
                attach.get("runId").unwrap_or(&Value::Null)
            )),
        );
        env.insert(
            "EO_MCP_RUN_DIRECTORY".into(),
            json!(crate::text::js_string(
                attach.get("directory").unwrap_or(&Value::Null)
            )),
        );
    }
    if let Some(scopes) = turn
        .get("memoryScopes")
        .filter(|s| s.as_array().is_some_and(|a| !a.is_empty()))
    {
        env.insert("EO_MCP_MEMORY_SCOPES".into(), json!(scopes.to_string()));
    }
    if let Some(bridge) = turn.get("writeBridge") {
        env.insert("EO_MCP_WRITE_BRIDGE".into(), json!(bridge.to_string()));
    }
    let server_path = text("serverPath").unwrap_or("");
    let mut launch = Map::new();
    match &node.eo_binary {
        None => {
            launch.insert("command".into(), json!(node.exec_path));
            launch.insert("args".into(), json!([server_path]));
        }
        Some(binary) => {
            env.shift_remove("ELECTRON_RUN_AS_NODE");
            launch.insert("command".into(), json!(binary));
            launch.insert("args".into(), json!([]));
        }
    }
    launch.insert("env".into(), Value::Object(env));
    launch
}

/// `agentMcpLaunch`: a server EO starts for an agent, through the Rust supervisor where EO uses it.
pub(crate) fn agent_mcp_launch(server: &Value, node: &NodeContext) -> Map<String, Value> {
    let command = server
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let args: Vec<Value> = server
        .get("args")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let env = server
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut launch = Map::new();
    let supervised = node.supervisor.as_ref().filter(|(_, script)| {
        command == node.exec_path && args.first().and_then(Value::as_str) == Some(script.as_str())
    });
    match supervised {
        Some((binary, _)) => {
            launch.insert("command".into(), json!(binary));
            launch.insert("args".into(), Value::Array(args[1..].to_vec()));
        }
        None => {
            launch.insert("command".into(), json!(command));
            launch.insert("args".into(), Value::Array(args));
        }
    }
    if !env.is_empty() {
        launch.insert("env".into(), Value::Object(env));
    }
    launch
}

fn stdio_entry(launch: Map<String, Value>) -> Value {
    let mut entry = Map::new();
    entry.insert("type".into(), json!("stdio"));
    entry.extend(launch);
    entry.insert("alwaysLoad".into(), json!(ALWAYS_LOAD_EO_SERVERS));
    Value::Object(entry)
}

/// `applyAttachments`: the lockdown, and how an attached server reaches the agent under it.
fn apply_attachments(
    options: &mut Map<String, Value>,
    tool_directory: Option<&str>,
    config: Option<&Value>,
    repository: Option<&Value>,
    serves_memory_read: bool,
) {
    if let Some(directory) = tool_directory {
        options.insert(
            "plugins".into(),
            json!([{ "type": "local", "path": directory, "skipMcpDiscovery": true }]),
        );
        if let Some(mcp_config) = attachments::mcp_config_path(directory) {
            let mut extra = options
                .get("extraArgs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            extra.insert("mcp-config".into(), json!(mcp_config));
            options.insert("extraArgs".into(), Value::Object(extra));
        }
    }
    if let Some(allowed) = config_allowed(config) {
        let mut offered: Vec<String> = tool_directory
            .map(attachments::server_tool_prefixes)
            .unwrap_or_default();
        if let Some(name) = repository
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str)
        {
            offered.push(format!("mcp__{name}"));
        }
        if serves_memory_read {
            offered.push(MEMORY_READ_TOOL.into());
        }
        let grants: Vec<String> = offered
            .into_iter()
            .filter(|g| !allowed.contains(g))
            .collect();
        if !grants.is_empty() {
            let all: Vec<String> = allowed.into_iter().chain(grants).collect();
            options.insert("allowedTools".into(), json!(all));
        }
    }
    if inherits_ambient(config) {
        options.insert("skills".into(), json!("all"));
        return;
    }
    options.insert("settingSources".into(), json!(["project"]));
    options.insert("strictMcpConfig".into(), json!(true));
    options.insert(
        "skills".into(),
        json!(
            tool_directory
                .map(attachments::skill_names)
                .unwrap_or_default()
        ),
    );
}

fn without_names(env: &mut Map<String, Value>, names: &[String]) {
    if names.is_empty() {
        return;
    }
    env.retain(|k, _| !names.contains(k));
}

pub(crate) fn without_reserved(variables: Option<&Value>) -> Map<String, Value> {
    match variables {
        Some(v @ Value::Object(_)) => {
            match core_schemas_environmentvariables_rs::port::without_reserved_environment_variables(
                v.clone(),
            ) {
                Ok(Value::Object(kept)) => kept,
                _ => Map::new(),
            }
        }
        _ => Map::new(),
    }
}

/// `credentialFiles` and `signInSockets` added to what a sandbox hides (`hiddenIn`).
pub(crate) fn hidden_in(hidden: &mut Vec<String>, env: &Env, home: &str) {
    let home = env
        .get("HOME")
        .filter(|h| !h.is_empty())
        .map_or(home, String::as_str)
        .to_string();
    let config = env
        .get("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| crate::paths::join(&[&home, ".config"]));
    let gh = env
        .get("GH_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| crate::paths::join(&[&config, "gh"]));
    let glab = env
        .get("GLAB_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| crate::paths::join(&[&config, "glab-cli"]));
    let mut found = vec![
        crate::paths::join(&[&gh, "hosts.yml"]),
        crate::paths::join(&[&glab, "config.yml"]),
        crate::paths::join(&[&home, ".git-credentials"]),
        crate::paths::join(&[&config, "git", "credentials"]),
        crate::paths::join(&[&home, ".ssh"]),
    ];
    if let Some(agent) = env.get("SSH_AUTH_SOCK").filter(|v| !v.is_empty()) {
        found.push(agent.clone());
    }
    if let Some(runtime) = env.get("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        found.push(crate::paths::join(&[runtime, "bus"]));
    }
    for path in found {
        if !hidden.contains(&path) {
            hidden.push(path);
        }
    }
}

fn strings_of(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `applyCompatibilityHolds`.
fn apply_holds(
    options: &mut Map<String, Value>,
    sources: Sources,
    model: Option<&str>,
    node: &NodeContext,
) {
    let spawn_env = env_of(options);
    let cwd = options
        .get("cwd")
        .and_then(Value::as_str)
        .unwrap_or(&node.cwd)
        .to_string();
    let model = model.map(str::to_string).or_else(|| {
        options
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let held = compat::holds(&spawn_env, &cwd, sources, model.as_deref(), &node.home);
    if !held.env.is_empty()
        && let Some(Value::Object(env)) = options.get_mut("env")
    {
        for (k, v) in held.env {
            env.insert(k, json!(v));
        }
    }
    if held.privacy_plugin_off {
        options.insert(
            "settings".into(),
            json!({ "enabledPlugins": { compat::PRIVACY_PLUGIN: false } }),
        );
    }
}

/// `buildOptions`.
pub fn build_options(
    turn: &Turn<'_>,
    adapter: &Adapter<'_>,
    node: &NodeContext,
) -> Result<Built, String> {
    let config = adapter.config;
    let model = turn.str("model").or_else(|| config_str(config, "model"));
    let effort = turn
        .str("reasoningEffort")
        .or_else(|| config_str(config, "effort"));
    let mut options = Map::new();
    options.insert("cwd".into(), json!(turn.cwd));
    if let Some(path) = adapter.executable_path.filter(|p| !p.is_empty()) {
        options.insert("pathToClaudeCodeExecutable".into(), json!(path));
    }
    if let Some(model) = model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = effort {
        options.insert("effort".into(), json!(effort));
    }
    options.insert("permissionMode".into(), json!("bypassPermissions"));
    options.insert("allowDangerouslySkipPermissions".into(), json!(true));
    if let Some(allowed) = config_allowed(config) {
        options.insert("allowedTools".into(), json!(allowed));
    }
    if let Some(resume) = turn.resume.as_deref().filter(|r| !r.is_empty()) {
        options.insert("resume".into(), json!(resume));
    }
    let output_schema = turn.get("outputSchema");
    if let Some(schema) = output_schema {
        options.insert(
            "outputFormat".into(),
            json!({ "type": "json_schema", "schema": strip_schema_dialect(schema) }),
        );
    }
    options.insert("includePartialMessages".into(), json!(true));
    if let Some(cents) = turn.get("budgetCents") {
        options.insert("maxBudgetUsd".into(), budget_usd(cents));
    }
    if turn.get("showReasoning").and_then(Value::as_bool) == Some(true) {
        options.insert(
            "thinking".into(),
            json!({ "type": "adaptive", "display": "summarized" }),
        );
    }
    if turn.flag("suggestNextMessage") {
        options.insert("promptSuggestions".into(), json!(true));
    }

    let repository = turn.get("repositoryMcp");
    let mut servers = Map::new();
    if let Some(repo) = repository {
        let name = repo
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        servers.insert(name, stdio_entry(agent_mcp_launch(repo, node)));
    }
    if let Some(eo_mcp) = adapter.eo_mcp {
        servers.insert(
            EO_SERVER_NAME.into(),
            stdio_entry(eo_mcp_launch(
                eo_mcp,
                adapter.enable_comment_tool,
                turn,
                node,
            )),
        );
    }
    if !servers.is_empty() {
        options.insert("mcpServers".into(), Value::Object(servers));
        options.insert("mcpServersDelivery".into(), json!("argv"));
    }

    let memory_scopes = turn
        .get("memoryScopes")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let tool_directory = turn.str("toolDirectory");
    apply_attachments(
        &mut options,
        tool_directory,
        config,
        repository,
        adapter.eo_mcp.is_some() && memory_scopes > 0,
    );

    let mut hooks = Vec::new();
    if adapter.search_nudge
        && let Some(repo) = repository
        && repo.get("answers").is_some_and(|a| !a.is_null())
        && repo.get("knows").and_then(Value::as_bool) == Some(true)
    {
        hooks.push(HookEntry {
            matcher: Some(SEARCH_TOOL_MATCHER.into()),
            hook: Hook::SearchNudge {
                root: turn.cwd.clone(),
            },
        });
    }
    if let Some(except) = turn.get("refuseCallsExcept").filter(|v| v.is_array()) {
        hooks.push(HookEntry {
            matcher: None,
            hook: Hook::Refusals {
                eo_tools: strings_of(Some(except)),
                repository_server: repository
                    .and_then(|r| r.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                answers: output_schema.is_some(),
            },
        });
    }
    if let Some(fence) = turn.get("fence") {
        hooks.push(HookEntry {
            matcher: None,
            hook: Hook::Fence {
                fence: fence.clone(),
            },
        });
    }

    // The CLI's environment: what EO inherited, EO's search PATH, the run's variables, and what
    // EO injects for the run over all of them (EO-84, EO-107, EO-453, EO-468, EO-487, EO-906).
    let mut injected = adapter.attachment_env.clone().unwrap_or_default();
    if turn.flag("streamAnswer") {
        injected.insert(
            "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING".into(),
            json!("1"),
        );
    }
    if !node.env.contains_key("CLAUDE_CODE_FORK_SUBAGENT") {
        injected.insert("CLAUDE_CODE_FORK_SUBAGENT".into(), json!("0"));
    }
    if let Some(key) = adapter.api_key.filter(|k| !k.is_empty()) {
        injected.insert("ANTHROPIC_API_KEY".into(), json!(key));
    }
    injected.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), json!("1"));
    let mut withheld = adapter.withheld.clone();
    withheld.extend(strings_of(turn.get("withheldEnvironmentVariables")));
    let mut env = node.env.clone();
    without_names(&mut env, &withheld);
    if let Some(path) = &node.spawn_path {
        env.insert("PATH".into(), json!(path));
    }
    let mut variables = without_reserved(turn.get("environmentVariables"));
    without_names(&mut variables, &withheld);
    env.extend(variables);
    env.extend(injected);
    options.insert("env".into(), Value::Object(env));

    let sources = if inherits_ambient(config) {
        Sources::All
    } else {
        Sources::Project
    };
    if let Some(sandbox) = turn.get("sandbox").filter(|_| !turn.describing) {
        let spawn_env = env_of(&options);
        let layers = compat::settings_layers(&turn.cwd, &spawn_env, sources, &node.home);
        let sandbox_withheld = strings_of(sandbox.get("withheld"));
        let restoring: Vec<String> = layers
            .iter()
            .flat_map(|layer| {
                layer
                    .env
                    .iter()
                    .filter(|(name, _)| sandbox_withheld.contains(name))
                    .map(move |(name, _)| format!("{name} in {}", layer.path))
            })
            .collect();
        if !restoring.is_empty() {
            return Err(format!(
                "EO did not run this sandboxed turn: the Claude settings it would load set {}, which a sandboxed agent is never given — the CLI hands a settings file's variables to every command. Remove them from that file, or turn this agent's sandbox off.",
                restoring.join(", ")
            ));
        }
        let mut hidden: Vec<String> = Vec::new();
        for path in strings_of(sandbox.get("hidden")) {
            if !hidden.contains(&path) {
                hidden.push(path);
            }
        }
        hidden_in(&mut hidden, &spawn_env, &node.home);
        hidden_in(
            &mut hidden,
            &compat::effective_environment(&spawn_env, &layers),
            &node.home,
        );
        options.insert(
            "sandbox".into(),
            json!({
                "enabled": true,
                "autoAllowBashIfSandboxed": true,
                "allowUnsandboxedCommands": false,
                "failIfUnavailable": true,
                "filesystem": { "allowWrite": strings_of(sandbox.get("writable")), "denyRead": hidden },
            }),
        );
        if let Some(Value::Object(env)) = options.get_mut("env") {
            without_names(env, &sandbox_withheld);
        }
    }
    apply_holds(&mut options, sources, None, node);
    Ok(Built { options, hooks })
}

/// `buildSideCallOptions`: one question, one answer, and nothing an agent is given.
pub fn build_side_call_options(
    opts: &Map<String, Value>,
    executable_path: Option<&str>,
    api_key: Option<&str>,
    node: &NodeContext,
) -> Map<String, Value> {
    let get = |k: &str| opts.get(k).filter(|v| !v.is_null());
    let mut options = Map::new();
    options.insert("cwd".into(), get("cwd").cloned().unwrap_or(Value::Null));
    if let Some(path) = executable_path.filter(|p| !p.is_empty()) {
        options.insert("pathToClaudeCodeExecutable".into(), json!(path));
    }
    if let Some(model) = get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = get("reasoningEffort")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    {
        options.insert("effort".into(), json!(effort));
    }
    options.insert(
        "systemPrompt".into(),
        get("system").cloned().unwrap_or(Value::Null),
    );
    options.insert("tools".into(), json!([]));
    options.insert("settingSources".into(), json!([]));
    options.insert("strictMcpConfig".into(), json!(true));
    options.insert("skills".into(), json!([]));
    options.insert("persistSession".into(), json!(false));
    options.insert("outputFormat".into(), json!({ "type": "json_schema", "schema": strip_schema_dialect(get("outputSchema").unwrap_or(&json!({}))) }));
    options.insert("permissionMode".into(), json!("bypassPermissions"));
    options.insert("allowDangerouslySkipPermissions".into(), json!(true));
    if let Some(cents) = get("budgetCents") {
        options.insert("maxBudgetUsd".into(), budget_usd(cents));
    }
    options.insert("includePartialMessages".into(), json!(true));
    let mut env = node.env.clone();
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        env.insert("ANTHROPIC_API_KEY".into(), json!(key));
    }
    env.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), json!("1"));
    options.insert("env".into(), Value::Object(env));
    apply_holds(&mut options, Sources::None, None, node);
    options
}

/// `warmKeyOf`: what a warm query must have been started with for a turn to adopt it. A bearer
/// minted per turn is matched by its name, never its value.
pub fn warm_key(
    options: &Map<String, Value>,
    hooks: &[HookEntry],
    warm_key: Option<&str>,
    per_turn: &[String],
    scope: Option<&Value>,
) -> String {
    let mut options = options.clone();
    if let Some(Value::Object(env)) = options.get_mut("env") {
        for name in per_turn {
            if env.contains_key(name) {
                env.insert(name.clone(), json!("<per turn>"));
            }
        }
    }
    // A hook is a function the TypeScript's `JSON.stringify` writes as nothing at all: a
    // matcher's `hooks` list of functions becomes a list of nulls.
    if !hooks.is_empty() {
        let entries: Vec<Value> = hooks
            .iter()
            .map(|h| match &h.matcher {
                Some(m) => json!({ "matcher": m, "hooks": [null] }),
                None => json!({ "hooks": [null] }),
            })
            .collect();
        options.insert("hooks".into(), json!({ "PreToolUse": entries }));
    }
    let memory = scope
        .and_then(|s| s.get("memoryMaxMb"))
        .cloned()
        .unwrap_or(Value::Null);
    json!([
        Value::Object(options),
        warm_key.map_or(Value::Null, |k| json!(k)),
        memory
    ])
    .to_string()
}

/// `describeSession`'s answer, read off the options a turn would be opened with.
pub fn describe(built: &Built, config: Option<&Value>, tool_directory: Option<&str>) -> Value {
    let o = &built.options;
    let mut servers: Vec<Value> = o
        .get("mcpServers")
        .and_then(Value::as_object)
        .map(|m| {
            attachments::js_keys(m)
                .into_iter()
                .map(|k| json!(k))
                .collect()
        })
        .unwrap_or_default();
    if let Some(directory) = tool_directory {
        servers.extend(
            attachments::read_servers(directory)
                .into_iter()
                .map(|(name, _)| json!(name)),
        );
    }
    json!({
        "instructionsSlot": "systemPrompt",
        "model": o.get("model").cloned().unwrap_or(Value::Null),
        "reasoningEffort": o.get("effort").cloned().unwrap_or(Value::Null),
        "policy": [{ "name": "permissionMode", "value": o.get("permissionMode").and_then(Value::as_str).unwrap_or("undefined") }],
        "mcpServers": servers,
        "allowedTools": o.get("allowedTools").cloned().unwrap_or(Value::Null),
        "skills": o.get("skills").filter(|s| s.is_array()).cloned().unwrap_or_else(|| json!([])),
        "inheritsAmbientConfig": inherits_ambient(config),
    })
}
