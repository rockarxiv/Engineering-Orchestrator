//! What a Codex turn's app-server is launched with (`buildCodexOptions` and the rest of
//! `providers/codex.ts`'s option building): `mcp_servers` written inline, as Codex takes them
//! (EO-203), the agent's servers by their own names, its repository server, EO's own and the
//! administrative one; the spawn environment and its secrets; the search hook; memory off; the
//! sandbox; and the thread's options.
//!
//! What only Node can read is read there and sent with the turn, at the moment the TypeScript
//! read it: the administrative bearer (`admin`), the declared values of the agent's servers
//! (`serverSecret`, in `declaredValues`'s order), and the Codex home where Node names it.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::client::{ClientOptions, Guard, Release};
use super::events::EO_MCP_SERVER;
use super::hook;
use crate::node::NodeContext;

/// `ADMIN_MCP_SERVER_NAME`.
pub const ADMIN_MCP_SERVER: &str = "eo_admin";
pub const SANDBOX_PROFILE: &str = "eo";
const HEADER_VARIABLE_PREFIX: &str = "EO_MCP_HEADER_";

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `deliveredServers`.
pub fn delivered_servers(servers: &[Value]) -> Vec<Value> {
    servers
        .iter()
        .filter(|s| {
            core_schemas_mcpservers_rs::port::is_deliverable_mcp_server((*s).clone())
                .is_ok_and(|v| truthy(&v))
        })
        .cloned()
        .collect()
}

fn strings(value: Option<&Value>) -> Vec<String> {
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

fn env_names(server: &Value) -> Vec<String> {
    strings(server.get("envNames"))
}

/// `bearerTokenEnvName`.
fn bearer_token_env_name(server: &Value) -> Option<String> {
    let config = server.get("config")?;
    if config.get("transport").and_then(Value::as_str) == Some("stdio") {
        return None;
    }
    let auth = config.get("auth")?;
    if auth.get("kind").and_then(Value::as_str) != Some("bearer") {
        return None;
    }
    let name = crate::text::js_trim(auth.get("tokenEnvName")?.as_str()?);
    (!name.is_empty()).then(|| name.to_string())
}

/// `ENV_REFERENCE` expanded: `${NAME}` and `${NAME:-default}`.
fn expand_env_references(text: &str, source: &Map<String, Value>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}').filter(|e| *e > 0) else {
            out.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..start]);
        let body = &after[..end];
        let (name, default) = match body.find(":-") {
            Some(split) => (&body[..split], Some(&body[split + 2..])),
            None => (body, None),
        };
        match source.get(name).and_then(Value::as_str) {
            Some(value) => out.push_str(value),
            None => match default {
                Some(default) => out.push_str(default),
                None => out.push_str(&rest[start..start + 2 + end + 1]),
            },
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn has_env_reference(text: &str) -> bool {
    text.find("${")
        .is_some_and(|start| text[start + 2..].find('}').is_some_and(|end| end > 0))
}

struct Headers {
    values: Map<String, Value>,
    taken: HashSet<String>,
    next: usize,
}

impl Headers {
    fn allocate(&mut self) -> String {
        loop {
            let name = format!("{HEADER_VARIABLE_PREFIX}{}", self.next);
            self.next += 1;
            if !self.taken.contains(&name) {
                return name;
            }
        }
    }
}

/// `codexServerEntry`: one agent server as Codex's `mcp_servers.<name>` takes it — a stdio
/// server's declared names as `env_vars`, a remote one's bearer by the variable that holds it,
/// and a header that names a variable expanded into one of EO's own (EO-203).
fn server_entry(server: &Value, source: &Map<String, Value>, headers: &mut Headers) -> Value {
    let config = server.get("config").cloned().unwrap_or(Value::Null);
    if config.get("transport").and_then(Value::as_str) == Some("stdio") {
        let mut entry = Map::new();
        entry.insert(
            "command".into(),
            config.get("command").cloned().unwrap_or(Value::Null),
        );
        entry.insert(
            "args".into(),
            config.get("args").cloned().unwrap_or(json!([])),
        );
        let names = env_names(server);
        if !names.is_empty() {
            entry.insert("env_vars".into(), json!(names));
        }
        return Value::Object(entry);
    }
    let mut typed = Map::new();
    let mut from_environment = Map::new();
    if let Some(Value::Object(declared)) = config.get("headers") {
        for header in crate::attachments::js_keys(declared) {
            let value = declared[header.as_str()].as_str().unwrap_or("");
            if !has_env_reference(value) {
                typed.insert(header.clone(), json!(value));
                continue;
            }
            let variable = headers.allocate();
            headers.values.insert(
                variable.clone(),
                json!(expand_env_references(value, source)),
            );
            from_environment.insert(header.clone(), json!(variable));
        }
    }
    let mut entry = Map::new();
    entry.insert(
        "url".into(),
        config.get("url").cloned().unwrap_or(Value::Null),
    );
    if let Some(token) = bearer_token_env_name(server) {
        entry.insert("bearer_token_env_var".into(), json!(token));
    }
    if !typed.is_empty() {
        entry.insert("http_headers".into(), Value::Object(typed));
    }
    if !from_environment.is_empty() {
        entry.insert("env_http_headers".into(), Value::Object(from_environment));
    }
    Value::Object(entry)
}

/// `eoMcpLaunch`: EO's own stdio service, through the Rust binary where EO uses it.
fn eo_mcp_launch(
    eo_mcp: &Value,
    turn: &Map<String, Value>,
    skill_slugs: &[String],
    node: &NodeContext,
) -> Value {
    let text = |key: &str| {
        eo_mcp
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let on = |key: &str| eo_mcp.get(key).is_some_and(truthy);
    let bit = |b: bool| json!(if b { "1" } else { "0" });
    let mut env = Map::new();
    env.insert("ELECTRON_RUN_AS_NODE".into(), json!("1"));
    if let Some(db) = text("dbPath") {
        env.insert("EO_MCP_DB_PATH".into(), json!(db));
    }
    if let Some(root) = text("runtimeRoot") {
        env.insert("EO_MCP_RUNTIME_ROOT".into(), json!(root));
    }
    env.insert(
        "EO_MCP_COMMENT_ENABLED".into(),
        bit(on("enableCommentTool")),
    );
    env.insert("EO_MCP_CONFIG_ENABLED".into(), bit(on("enableConfigTools")));
    env.insert(
        "EO_MCP_FULL_THREAD_ENABLED".into(),
        bit(on("enableFullThread")),
    );
    env.insert(
        "EO_MCP_MEMORY_NOTE_ENABLED".into(),
        bit(on("enableMemoryNote")),
    );
    if let Some(attach) = turn.get("attachFrom").filter(|a| truthy(a)) {
        env.insert(
            "EO_MCP_RUN_ID".into(),
            attach.get("runId").cloned().unwrap_or(Value::Null),
        );
        env.insert(
            "EO_MCP_RUN_DIRECTORY".into(),
            attach.get("directory").cloned().unwrap_or(Value::Null),
        );
    }
    if let Some(scopes) = turn
        .get("memoryScopes")
        .filter(|s| s.as_array().is_some_and(|a| !a.is_empty()))
    {
        env.insert("EO_MCP_MEMORY_SCOPES".into(), json!(scopes.to_string()));
    }
    if let Some(bridge) = turn.get("writeBridge").filter(|b| truthy(b)) {
        env.insert("EO_MCP_WRITE_BRIDGE".into(), json!(bridge.to_string()));
    }
    if !skill_slugs.is_empty() {
        env.insert(
            "EO_MCP_SKILLS".into(),
            json!(json!(skill_slugs).to_string()),
        );
    }
    let mut launch = Map::new();
    match &node.eo_binary {
        None => {
            launch.insert("command".into(), json!(node.exec_path));
            launch.insert("args".into(), json!([text("serverPath").unwrap_or("")]));
        }
        Some(binary) => {
            env.shift_remove("ELECTRON_RUN_AS_NODE");
            launch.insert("command".into(), json!(binary));
            launch.insert("args".into(), json!([]));
        }
    }
    launch.insert("env".into(), Value::Object(env));
    Value::Object(launch)
}

fn without_names(env: &Map<String, Value>, names: &HashSet<String>) -> Map<String, Value> {
    env.iter()
        .filter(|(k, _)| !names.contains(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn spread(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        into.insert(k.clone(), v.clone());
    }
}

/// `codexSandboxConfig`.
pub fn sandbox_config(writable: &[String], hidden: &[String]) -> Map<String, Value> {
    let mut filesystem = Map::new();
    for path in writable {
        filesystem.insert(path.clone(), json!("write"));
    }
    filesystem.insert(":slash_tmp".into(), json!("read"));
    filesystem.insert(":tmpdir".into(), json!("read"));
    for path in hidden {
        filesystem.insert(path.clone(), json!("none"));
    }
    let mut config = Map::new();
    config.insert("default_permissions".into(), json!(SANDBOX_PROFILE));
    config.insert(
        "permissions".into(),
        json!({ SANDBOX_PROFILE: { "extends": ":workspace", "network": { "enabled": true }, "filesystem": filesystem } }),
    );
    config
}

fn string_env(env: &Map<String, Value>) -> HashMap<String, String> {
    env.iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
        .collect()
}

/// `hiddenIn`: what the sandbox hides, with the credentials and sign-in sockets the launch
/// environment points at.
fn hidden_in(hidden: &[String], env: &Map<String, Value>, home: &str) -> Vec<String> {
    let mut all = Vec::new();
    for path in hidden {
        if !all.contains(path) {
            all.push(path.clone());
        }
    }
    crate::claude::options::hidden_in(&mut all, &string_env(env), home);
    all
}

/// `codexSandboxConfigProblem`.
fn sandbox_config_problem(
    config: &Value,
    withheld: &[String],
    hidden: &[String],
    launch: &Map<String, Value>,
    homedir: &str,
) -> Option<String> {
    let set = config
        .get("shell_environment_policy")
        .filter(|p| p.is_object())
        .and_then(|p| p.get("set"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let restoring: Vec<&String> = set.keys().filter(|name| withheld.contains(name)).collect();
    if !restoring.is_empty() {
        let names: Vec<&str> = restoring.iter().map(|s| s.as_str()).collect();
        return Some(format!(
            "EO did not run this sandboxed turn: Codex's configuration sets {} for every command ([shell_environment_policy] set), which a sandboxed agent is never given. Remove them from that file, or turn this agent's sandbox off.",
            names.join(", ")
        ));
    }
    let mut environment = launch.clone();
    for (k, v) in &set {
        if v.is_string() {
            environment.insert(k.clone(), v.clone());
        }
    }
    let home = environment
        .get("HOME")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
        .unwrap_or(homedir)
        .to_string();
    let missing: Vec<String> = hidden_in(hidden, &environment, &home)
        .into_iter()
        .filter(|p| !hidden.contains(p))
        .collect();
    if !missing.is_empty() {
        return Some(format!(
            "EO did not run this sandboxed turn: Codex's configuration ([shell_environment_policy] set) moves where commands look for credentials, to {}, which its sandbox would not hide. Remove those variables from that file, or turn this agent's sandbox off.",
            missing.join(", ")
        ));
    }
    None
}

/// What the provider holds that the options are built from.
pub struct Adapter<'a> {
    pub executable: Option<&'a str>,
    pub eo_mcp: Option<&'a Value>,
    pub attached: &'a [Value],
}

/// The bearer Node minted for this turn (`admin(directory)`), by its lease.
#[derive(Clone)]
pub struct AdminLease {
    pub id: String,
    pub environment: Map<String, Value>,
    pub url: String,
    pub env_name: String,
}

impl AdminLease {
    pub fn read(value: Option<&Value>) -> Option<Self> {
        let value = value.filter(|v| !v.is_null())?;
        Some(Self {
            id: value.get("id")?.as_str()?.into(),
            environment: value
                .get("environment")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            url: value
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
            env_name: value
                .get("envName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
        })
    }
}

/// What Node read for one client: the bearer, and the declared values of the agent's servers.
pub struct Reads {
    pub admin: Option<AdminLease>,
    pub values: Map<String, Value>,
    pub withheld: Vec<String>,
}

/// The turn's search hook as the CLI is launched with it.
pub struct HookDelivery {
    pub command: String,
    pub matcher: String,
    pub env: Vec<(String, String)>,
    pub trust: hook::Trust,
}

/// `codexOptionsWith`.
#[allow(clippy::too_many_arguments)]
pub fn client_options(
    adapter: &Adapter<'_>,
    reads: &Reads,
    turn: &Map<String, Value>,
    search_hook: Option<&HookDelivery>,
    skill_slugs: &[String],
    home: Option<&str>,
    node: &NodeContext,
    release: Option<Release>,
) -> ClientOptions {
    let attached = delivered_servers(adapter.attached);
    let inherited = node.env.clone();
    let variables = crate::claude::options::without_reserved(turn.get("environmentVariables"));
    let sandbox = turn.get("sandbox").filter(|s| s.is_object());
    let sandbox_withheld: HashSet<String> = strings(sandbox.and_then(|s| s.get("withheld")))
        .into_iter()
        .collect();
    let read_values: Map<String, Value> = reads.values.clone();
    let mut withheld: Vec<String> = reads.withheld.clone();
    let kept_values = if sandbox_withheld.is_empty() {
        read_values.clone()
    } else {
        without_names(&read_values, &sandbox_withheld)
    };
    let withheld_names: Vec<String> = strings(turn.get("withheldEnvironmentVariables"))
        .into_iter()
        .chain(strings(sandbox.and_then(|s| s.get("withheld"))))
        .collect();
    for name in &withheld_names {
        if !withheld.contains(name) {
            withheld.push(name.clone());
        }
    }
    let withheld_set: HashSet<String> = withheld.iter().cloned().collect();
    let mut expansion = Map::new();
    let mut base = inherited.clone();
    spread(&mut base, &variables);
    spread(&mut expansion, &without_names(&base, &withheld_set));
    spread(&mut expansion, &kept_values);
    let mut taken: HashSet<String> = HashSet::new();
    taken.extend(inherited.keys().cloned());
    taken.extend(variables.keys().cloned());
    taken.extend(kept_values.keys().cloned());
    for server in &attached {
        taken.extend(env_names(server));
        taken.extend(bearer_token_env_name(server));
    }
    if let Some(admin) = &reads.admin {
        taken.extend(admin.environment.keys().cloned());
    }
    if let Some(hook) = search_hook {
        taken.extend(hook.env.iter().map(|(k, _)| k.clone()));
    }
    let mut headers = Headers {
        values: Map::new(),
        taken,
        next: 1,
    };
    let mut servers = Map::new();
    for server in &attached {
        let name = server
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let entry = server_entry(server, &expansion, &mut headers);
        servers.insert(name, entry);
    }
    if let Some(repository) = turn.get("repositoryMcp").filter(|r| r.is_object()) {
        let name = repository
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        servers.insert(
            name,
            Value::Object(crate::claude::options::agent_mcp_launch(repository, node)),
        );
    }
    if let Some(eo_mcp) = adapter.eo_mcp {
        servers.insert(
            EO_MCP_SERVER.into(),
            eo_mcp_launch(eo_mcp, turn, skill_slugs, node),
        );
    }
    if let Some(admin) = &reads.admin {
        servers.insert(
            ADMIN_MCP_SERVER.into(),
            json!({ "url": admin.url, "bearer_token_env_var": admin.env_name }),
        );
    }

    // `codexSpawnEnvironment`.
    let mut spawn = kept_values.clone();
    spread(&mut spawn, &headers.values);
    if let Some(admin) = &reads.admin {
        spread(&mut spawn, &admin.environment);
    }
    if let Some(hook) = search_hook {
        for (k, v) in &hook.env {
            spawn.insert(k.clone(), json!(v));
        }
    }
    if let Some(home) = home {
        spawn.insert("CODEX_HOME".into(), json!(home));
    }
    let path = node.spawn_path.clone();
    let spawn_env =
        if path.is_none() && spawn.is_empty() && variables.is_empty() && withheld_set.is_empty() {
            None
        } else {
            let mut base = inherited.clone();
            if let Some(path) = &path {
                base.insert("PATH".into(), json!(path));
            }
            spread(&mut base, &variables);
            let mut env = without_names(&base, &withheld_set);
            spread(&mut env, &spawn);
            Some(env)
        };
    let env = match (sandbox.is_some(), &spawn_env) {
        (true, Some(spawn_env)) => Some(without_names(spawn_env, &sandbox_withheld)),
        _ => spawn_env.clone(),
    };
    let mut launch = inherited.clone();
    spread(&mut launch, &variables);
    spread(&mut launch, &read_values);
    if let Some(spawn_env) = &spawn_env {
        spread(&mut launch, spawn_env);
    }
    let effective_hidden = sandbox.map(|s| {
        let home = launch
            .get("HOME")
            .and_then(Value::as_str)
            .filter(|h| !h.is_empty())
            .unwrap_or(&node.home)
            .to_string();
        hidden_in(&strings(s.get("hidden")), &launch, &home)
    });

    let mut config = Map::new();
    if !servers.is_empty() {
        config.insert("mcp_servers".into(), Value::Object(servers));
    }
    if let Some(hook) = search_hook {
        let mut hooks = hook::entries(&hook.command, &hook.matcher)
            .as_object()
            .cloned()
            .unwrap_or_default();
        hooks.insert(
            "state".into(),
            json!({ hook.trust.key.clone(): { "trusted_hash": hook.trust.hash } }),
        );
        config.insert("hooks".into(), Value::Object(hooks));
    }
    config.insert("features".into(), json!({ "memories": false }));
    config.insert(
        "memories".into(),
        json!({ "generate_memories": false, "use_memories": false }),
    );
    if let (Some(sandbox), Some(hidden)) = (sandbox, &effective_hidden) {
        spread(
            &mut config,
            &sandbox_config(&strings(sandbox.get("writable")), hidden),
        );
    }

    let guard: Option<Guard> = match (sandbox, effective_hidden) {
        (Some(sandbox), Some(hidden)) => {
            let withheld = strings(sandbox.get("withheld"));
            let launch = launch.clone();
            let home = node.home.clone();
            Some(std::sync::Arc::new(move |config: &Value| {
                sandbox_config_problem(config, &withheld, &hidden, &launch, &home)
            }))
        }
        _ => None,
    };
    ClientOptions {
        executable: adapter
            .executable
            .filter(|e| !e.is_empty())
            .map(str::to_string),
        config: Some(config),
        env,
        per_turn_env: reads
            .admin
            .as_ref()
            .map(|a| a.environment.keys().cloned().collect())
            .unwrap_or_default(),
        shutdown_grace_ms: super::client::SHUTDOWN_GRACE_MS,
        kill_grace_ms: super::app_server::END_GRACE_MS,
        config_guard: guard,
        after_turn: if reads.admin.is_some() { release } else { None },
        on_unmapped: None,
        node: node.clone(),
        fake: None,
    }
}

/// `codexSideCallClientOptions`: none of an agent's servers, hooks or attachments, its tools
/// switched off, and the one-model catalogue.
pub fn side_call_options(
    executable: Option<&str>,
    home: &str,
    catalog: &str,
    node: &NodeContext,
) -> ClientOptions {
    let mut options = client_options(
        &Adapter {
            executable,
            eo_mcp: None,
            attached: &[],
        },
        &Reads {
            admin: None,
            values: Map::new(),
            withheld: Vec::new(),
        },
        &Map::new(),
        None,
        &[],
        Some(home),
        node,
        None,
    );
    let mut config = options.config.take().unwrap_or_default();
    let mut features = config
        .get("features")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for switch in super::lockdown::FEATURES_OFF {
        features.insert((*switch).into(), json!(false));
    }
    config.insert("features".into(), Value::Object(features));
    config.insert("skills".into(), super::lockdown::skills_off());
    config.insert("model_catalog_json".into(), json!(catalog));
    options.config = Some(config);
    options
}

/// `threadOptionsFrom`.
pub fn thread_options(opts: &Map<String, Value>, config: Option<&Value>) -> Map<String, Value> {
    let text = |m: Option<&Value>, k: &str| {
        m.and_then(|m| m.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let opts_value = Value::Object(opts.clone());
    // `opts.model ?? config?.model`: an empty string is still the turn's, and names no model.
    let nullish = |k: &str| {
        opts.get(k)
            .filter(|v| !v.is_null())
            .or_else(|| config.and_then(|c| c.get(k)))
            .filter(|v| truthy(v))
            .cloned()
    };
    let model = nullish("model");
    let effort = nullish("reasoningEffort");
    let mut thread = Map::new();
    if let Some(cwd) = text(Some(&opts_value), "cwd") {
        thread.insert("workingDirectory".into(), json!(cwd));
    }
    if let Some(scope) = opts.get("processScope").filter(|s| truthy(s)) {
        thread.insert("processScope".into(), scope.clone());
    }
    if let Some(show) = opts.get("showReasoning").and_then(Value::as_bool) {
        thread.insert(
            "reasoningSummary".into(),
            json!(if show { "auto" } else { "none" }),
        );
    }
    if let Some(model) = model {
        thread.insert("model".into(), model);
    }
    if let Some(effort) = effort {
        thread.insert("modelReasoningEffort".into(), effort);
    }
    if !opts.get("sandbox").is_some_and(truthy) {
        thread.insert("sandboxMode".into(), json!("danger-full-access"));
    }
    thread.insert("approvalPolicy".into(), json!("never"));
    if let Some(search) = config.and_then(|c| c.get("webSearchEnabled")) {
        thread.insert("webSearchEnabled".into(), search.clone());
    }
    thread
}

/// `codexSideCallThreadOptions`.
pub fn side_call_thread_options(opts: &Map<String, Value>) -> Map<String, Value> {
    let mut thread = Map::new();
    thread.insert(
        "workingDirectory".into(),
        opts.get("cwd").cloned().unwrap_or(Value::Null),
    );
    if let Some(model) = opts.get("model").filter(|m| truthy(m)) {
        thread.insert("model".into(), model.clone());
    }
    if let Some(effort) = opts.get("reasoningEffort").filter(|m| truthy(m)) {
        thread.insert("modelReasoningEffort".into(), effort.clone());
    }
    thread.insert("sandboxMode".into(), json!("read-only"));
    thread.insert("approvalPolicy".into(), json!("never"));
    thread.insert("webSearchEnabled".into(), json!(false));
    if let Some(system) = opts.get("system") {
        thread.insert("baseInstructions".into(), system.clone());
    }
    thread.insert("ephemeral".into(), json!(true));
    thread
}

/// `codexServerNames`.
pub fn server_names(
    adapter: &Adapter<'_>,
    repository: Option<&Value>,
    has_admin: bool,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |n: String| {
        if !names.contains(&n) {
            names.push(n);
        }
    };
    for server in delivered_servers(adapter.attached) {
        add(server
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string());
    }
    if let Some(name) = repository
        .and_then(|r| r.get("name"))
        .and_then(Value::as_str)
    {
        add(name.to_string());
    }
    if adapter.eo_mcp.is_some() {
        add(EO_MCP_SERVER.into());
    }
    if has_admin {
        add(ADMIN_MCP_SERVER.into());
    }
    names
}

/// `buildCodexOptions({ executablePath, codexHome: () => home }).env`: the side calls' home's
/// spawn environment, as asking it for its models runs in it.
pub fn side_call_env(home: &str, node: &NodeContext) -> Option<Map<String, Value>> {
    client_options(
        &Adapter {
            executable: None,
            eo_mcp: None,
            attached: &[],
        },
        &Reads {
            admin: None,
            values: Map::new(),
            withheld: Vec::new(),
        },
        &Map::new(),
        None,
        &[],
        Some(home),
        node,
        None,
    )
    .env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_header_references() {
        let source: Map<String, Value> =
            serde_json::from_value(json!({ "TOKEN": "s3cret" })).unwrap();
        assert_eq!(
            expand_env_references("Bearer ${TOKEN}", &source),
            "Bearer s3cret"
        );
        assert_eq!(
            expand_env_references("${MISSING:-x}-${MISSING}", &source),
            "x-${MISSING}"
        );
        assert!(has_env_reference("a ${B} c"));
        assert!(!has_env_reference("a ${} c"));
    }
}
