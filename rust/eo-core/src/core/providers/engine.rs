//! `engine.ts`'s providers: `providerForAgent` and its cache (at most one provider per agent,
//! a superseded one's warm process dropped), `buildProvider`, `providerCacheKey`,
//! `dispatchEnvironment` and `readAttachmentEnv`, `runtimePathFor`, `codexServerSecretReader`,
//! `codexHomePreflight` and `sweepUnusedCodexHomes` — on [`ProviderHostClient`], since the core
//! always runs its adapters in the provider host.
//!
//! What is asked of what is not ported yet: the resolver (`resolveAgentAttachments`), the
//! developer pack's repository-intelligence switch (`repositoryIntelligenceFingerprint` over
//! `readRepositoryIntelligenceConfig`, one question — the pack's, so the core only names it,
//! invariant 13), and the sweep's `listAgents`/`isItemLive`. `managedRuntimeEnabled` is the
//! caller's ([`managed_runtime_enabled`] on the core's store). The demo provider
//! (`createDemoProvider`) is a live seam.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::admin_delivery::{AdminHost, admin_dispatch_for};
use super::client::ApiKeyFn;
use super::client::{
    ClaudeOptions, ClaudeProvider, CodexOptions, CodexProvider, ForkResult, HostTurn,
    ProviderHostClient, ServerSecretRead, TurnOptions,
};
use super::demo::{DemoProvider, DemoScripts};
use super::fingerprint::agent_surface_key;
use super::seams::{SearchNudge, ask};
use super::secrets::{
    SecretRead, SecretStore, SecretsAt, read_mcp_server_secret, read_organisation_secret_entry,
};
use super::server_environment::{OrganisationReader, attachment_environment};
use crate::core::runtimes::catalog::{
    CLAUDE_SDK, Runtime, install_directory, node_arch, node_platform,
};
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Unported;

/// `ProviderIdentity`: everything about a provider that comes from the process.
#[derive(Debug, Clone, Default)]
pub struct ProviderIdentity {
    pub eo_mcp_server_path: String,
    pub db_path: Option<String>,
    pub runtime_root: String,
    pub executable_path: Option<String>,
    pub sdk_entry_path: Option<String>,
    pub api_key_directory: Option<String>,
    pub demo_provider_delay_ms: Option<f64>,
    pub codex_home_roots: Option<Vec<String>>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// `providerCacheKey(agent, db, identity)`.
pub fn provider_cache_key(
    agent: &Value,
    unported: &dyn Unported,
    identity: &ProviderIdentity,
) -> Outcome<String> {
    let attachments = agent_surface_key(unported, text(agent, "id"))?;
    // `repositoryIntelligenceFingerprint(readRepositoryIntelligenceConfig(db))`: the developer
    // pack's switch, read where it is kept, asked as one question (invariant 13).
    let intelligence = ask(unported, "repositoryIntelligenceFingerprint", Vec::new())?;
    let intelligence = match intelligence {
        Value::String(text) => text,
        other => other.to_string(),
    };
    let parts = [
        text(agent, "id").to_owned(),
        text(agent, "provider").to_owned(),
        identity.executable_path.clone().unwrap_or_default(),
        identity.sdk_entry_path.clone().unwrap_or_default(),
        identity.eo_mcp_server_path.clone(),
        identity.db_path.clone().unwrap_or_default(),
        identity.runtime_root.clone(),
        identity.api_key_directory.clone().unwrap_or_default(),
        agent["config"].to_string(),
        attachments,
        eo_js::number_to_string(identity.demo_provider_delay_ms.unwrap_or(0.0)),
        intelligence,
        identity
            .codex_home_roots
            .clone()
            .unwrap_or_default()
            .join("|"),
    ];
    Ok(parts.join(":"))
}

/// `configuredExecutablePath(agent)`.
pub fn configured_executable_path(agent: &Value) -> Option<String> {
    agent["config"]["executablePath"]
        .as_str()
        .filter(|path| !path.trim_matches(eo_js::is_js_whitespace).is_empty())
        .map(str::to_owned)
}

/// `findBinary(directory, name, depth)`: files first, then directories, depth-limited.
fn find_binary(directory: &Path, name: &str, depth: i32) -> Option<PathBuf> {
    if depth < 0 || !directory.exists() {
        return None;
    }
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(directory).ok()?.flatten().collect();
    for entry in &entries {
        let full = directory.join(entry.file_name());
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry.file_name() == name
            && eo_process::sys::executable(&full)
        {
            return Some(full);
        }
    }
    entries
        .iter()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .find_map(|entry| find_binary(&directory.join(entry.file_name()), name, depth - 1))
}

/// `runtimePathFor(provider, runtimeRoot, db, configuredPath)`: where the agent's CLI is.
/// `managed_enabled` is `managedRuntimeEnabled(db, provider)`.
pub fn runtime_path_for(
    provider: &str,
    runtime_root: &str,
    managed_enabled: &dyn Fn(&str) -> Outcome<bool>,
    configured: Option<&str>,
) -> Outcome<Option<String>> {
    let Some(runtime) = Runtime::of(provider) else {
        return Ok(None);
    };
    let enabled = managed_enabled(provider)?;
    if let Some(path) = configured.filter(|path| !path.is_empty()) {
        return Ok(Some(path.to_owned()));
    }
    if !enabled {
        return Ok(None);
    }
    let Some(pinned) = runtime.version_for(node_platform(), node_arch()) else {
        return Ok(None);
    };
    let directory = install_directory(Path::new(runtime_root), runtime, &pinned);
    Ok(
        find_binary(&directory, runtime.binary_name(node_platform()), 6)
            .map(|found| found.to_string_lossy().into_owned()),
    )
}

/// `managedRuntimeEnabled({ db }, provider)` on the core's store: the stored switch, `true` with
/// none; `false` only for a stored `false`.
pub fn managed_runtime_enabled(store: &crate::core::store::Store, provider: &str) -> Outcome<bool> {
    let key = format!("runtimes.enabled.{provider}");
    let value = store.read(|connection| {
        crate::core::repo::settings::get_setting(connection, &key, &Value::Bool(true))
    })?;
    Ok(value != Value::Bool(false))
}

/// `managedRuntimeEnabled(db, provider)`.
pub type ManagedEnabledFn = Rc<dyn Fn(&str) -> Outcome<bool>>;

/// Where the values behind an agent's attached servers are kept.
#[derive(Clone, Copy)]
pub struct SecretStores<'a> {
    /// `McpServerSecretsOptions`.
    pub servers: Option<SecretsAt<'a>>,
    /// `OrganisationSecretsOptions`.
    pub organisation: Option<SecretsAt<'a>>,
}

/// `readAttachmentEnv(db, agent, secrets, organisationSecrets, variables)`: `{ env, withheld }`,
/// and the `[eo] …` warnings it printed, one per gap.
pub fn read_attachment_env(
    unported: &dyn Unported,
    agent: &Value,
    servers: SecretsAt<'_>,
    organisation: Option<SecretsAt<'_>>,
    variables: &Map<String, Value>,
) -> Outcome<(Value, Vec<String>)> {
    let read_organisation = organisation.map(|at| {
        move |name: &str| -> Outcome<SecretRead> { read_organisation_secret_entry(at, name) }
    });
    let organisation_reader: Option<&OrganisationReader<'_>> = read_organisation
        .as_ref()
        .map(|read| read as &OrganisationReader<'_>);
    let read = attachment_environment(
        unported,
        text(agent, "id"),
        servers,
        organisation_reader,
        variables,
    )?;
    let warnings = read
        .unresolved
        .iter()
        .map(|gap| {
            format!(
                "[eo] {}'s \"{}\" server declares {}, and EO {}.",
                text(agent, "name"),
                text(gap, "server"),
                text(gap, "name"),
                if gap["reason"] == "absent" {
                    "has no value for it"
                } else {
                    "can no longer read the value it holds for it"
                }
            )
        })
        .collect();
    Ok((
        json!({ "env": read.env, "withheld": read.withheld }),
        warnings,
    ))
}

/// `dispatchEnvironment(db, agent, secrets, organisationSecrets, variables)`: Claude's
/// `attachmentEnv`, nothing where EO holds no secret store.
pub fn dispatch_environment(
    unported: &dyn Unported,
    agent: &Value,
    stores: SecretStores<'_>,
    variables: &Map<String, Value>,
) -> Outcome<(Value, Vec<String>)> {
    match stores.servers {
        Some(servers) => {
            read_attachment_env(unported, agent, servers, stores.organisation, variables)
        }
        None => Ok((json!({ "env": {}, "withheld": [] }), Vec::new())),
    }
}

/// `codexServerSecretReader(attachedSecrets, organisationSecrets)`, asked for one name: the
/// organisation's value first (an unreadable one withheld), the server's own, then the run's
/// variables (EO-328, EO-377, EO-488).
pub fn codex_server_secret(
    stores: SecretStores<'_>,
    server_id: &str,
    name: &str,
    variables: &Map<String, Value>,
) -> Outcome<ServerSecretRead> {
    let theirs = match stores.organisation {
        Some(at) => read_organisation_secret_entry(at, name)?,
        None => SecretRead::Absent,
    };
    match theirs {
        SecretRead::Value(value) => return Ok(ServerSecretRead::Value(value)),
        SecretRead::Unreadable => return Ok(ServerSecretRead::Withheld),
        SecretRead::Absent => {}
    }
    if let Some(at) = stores.servers
        && let Some(own) = read_mcp_server_secret(at, server_id, name)?
    {
        return Ok(ServerSecretRead::Value(own));
    }
    Ok(match variables.get(name).and_then(Value::as_str) {
        Some(value) => ServerSecretRead::Value(value.to_owned()),
        None => ServerSecretRead::None,
    })
}

/// `ServerSecretRead` as JSON: a string, `null`, or `{ withheld: true }`.
pub fn server_secret_json(read: &ServerSecretRead) -> Value {
    match read {
        ServerSecretRead::Value(value) => json!(value),
        ServerSecretRead::None => Value::Null,
        ServerSecretRead::Withheld => json!({ "withheld": true }),
    }
}

/// A provider `buildProvider` made.
#[derive(Clone)]
pub enum BuiltProvider {
    Claude(Rc<ClaudeProvider>),
    Codex(Rc<CodexProvider>),
    /// `createDemoProvider`: an agent on `fake`, and every agent on a preview (F2).
    Demo(Rc<DemoProvider>),
}

impl BuiltProvider {
    /// `dropWarm()`: the demo keeps nothing warm.
    pub fn drop_warm(&self) {
        match self {
            Self::Claude(provider) => provider.drop_warm(),
            Self::Codex(provider) => provider.drop_warm(),
            Self::Demo(_) => {}
        }
    }

    /// `start(opts)`.
    pub fn start(&self, opts: &TurnOptions) -> Result<HostTurn, String> {
        match self {
            Self::Claude(provider) => provider.start(opts),
            Self::Codex(provider) => provider.start(opts),
            Self::Demo(provider) => provider.start(opts),
        }
    }

    /// `resume(threadId, message, opts)`.
    pub fn resume(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<HostTurn, String> {
        match self {
            Self::Claude(provider) => provider.resume(thread_id, message, opts),
            Self::Codex(provider) => provider.resume(thread_id, message, opts),
            Self::Demo(provider) => provider.resume(thread_id, message, opts),
        }
    }

    /// `fork(threadId, message, opts)`.
    pub async fn fork(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<ForkResult, String> {
        match self {
            Self::Claude(provider) => provider.fork(thread_id, message, opts).await,
            Self::Codex(provider) => provider.fork(thread_id, message, opts).await,
            Self::Demo(provider) => provider.fork(thread_id, message, opts).await,
        }
    }

    /// `prewarm(turn)`: nothing to warm on the demo, which the fake provider has no `prewarm` for.
    pub fn prewarm(&self, warm: &TurnOptions) {
        match self {
            Self::Claude(provider) => provider.prewarm(warm),
            Self::Codex(provider) => provider.prewarm(warm),
            Self::Demo(_) => {}
        }
    }

    /// Whether `self` and `other` are the one provider.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Claude(a), Self::Claude(b)) => Rc::ptr_eq(a, b),
            (Self::Codex(a), Self::Codex(b)) => Rc::ptr_eq(a, b),
            (Self::Demo(a), Self::Demo(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Owned copies of where the secrets are, for closures a provider keeps per turn.
#[derive(Clone)]
pub struct SecretsHome {
    pub directory: PathBuf,
    pub store: Rc<dyn SecretStore>,
}

impl SecretsHome {
    fn at(&self) -> SecretsAt<'_> {
        SecretsAt {
            directory: &self.directory,
            store: self.store.as_ref(),
        }
    }
}

/// What `providerForAgent` is given besides the agent: the process's identity and where the
/// per-turn reads go.
#[derive(Clone)]
pub struct ProviderContext {
    pub client: ProviderHostClient,
    /// What the not-yet-ported functions are asked of (the resolver, the pack's switch).
    pub unported: Rc<dyn Unported>,
    /// `managedRuntimeEnabled(db, provider)`.
    pub managed_enabled: ManagedEnabledFn,
    pub eo_mcp_server_path: String,
    pub db_path: Option<String>,
    pub runtime_root: String,
    pub demo_provider_delay_ms: Option<f64>,
    /// `apiKeys`: the keychain's directory, and `readApiKey(apiKeys, "claude")`.
    pub api_keys: Option<(String, ApiKeyFn)>,
    pub mcp_server_secrets: Option<SecretsHome>,
    pub organisation_secrets: Option<SecretsHome>,
    pub admin: Option<Rc<dyn AdminHost>>,
    pub codex_home_roots: Option<Vec<String>>,
    pub codex_search_hook_command_path: Option<String>,
    /// `repositorySearchNudge` (KAN-126), the pack's.
    pub search_nudge: Rc<dyn SearchNudge>,
    /// `createDemoProvider`'s routes, the backend's (F2); without them an agent on `fake` is
    /// refused rather than run.
    pub demo: Option<Rc<dyn DemoScripts>>,
    /// `console.warn`: where `readAttachmentEnv`'s and the unmapped events' lines go.
    pub warn: Rc<dyn Fn(&str)>,
}

/// The provider cache (`providerCache`): at most one provider per agent.
#[derive(Default)]
pub struct ProviderCache {
    entries: RefCell<Vec<(String, BuiltProvider)>>,
}

impl ProviderCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many providers it holds.
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.borrow().is_empty()
    }

    /// `providerForAgent(agent, …)`: the cached provider for this agent's surface, or a new one,
    /// the agent's superseded one dropped (and its warm process with it).
    pub fn provider_for_agent(
        &self,
        agent: &Value,
        context: &ProviderContext,
    ) -> Outcome<BuiltProvider> {
        let provider = text(agent, "provider");
        let executable_path = runtime_path_for(
            provider,
            &context.runtime_root,
            context.managed_enabled.as_ref(),
            configured_executable_path(agent).as_deref(),
        )?;
        let sdk_entry_path = (provider == "claude")
            .then(|| CLAUDE_SDK.resolve(Path::new(&context.runtime_root)))
            .flatten()
            .map(|path| path.to_string_lossy().into_owned());
        let identity = ProviderIdentity {
            eo_mcp_server_path: context.eo_mcp_server_path.clone(),
            db_path: context.db_path.clone(),
            runtime_root: context.runtime_root.clone(),
            executable_path: executable_path.clone(),
            sdk_entry_path,
            api_key_directory: context
                .api_keys
                .as_ref()
                .map(|(directory, _)| directory.clone()),
            demo_provider_delay_ms: context.demo_provider_delay_ms,
            codex_home_roots: context.codex_home_roots.clone(),
        };
        let key = provider_cache_key(agent, context.unported.as_ref(), &identity)?;
        if let Some((_, cached)) = self
            .entries
            .borrow()
            .iter()
            .find(|(existing, _)| *existing == key)
        {
            return Ok(cached.clone());
        }
        let prefix = format!("{}:", text(agent, "id"));
        let superseded: Vec<BuiltProvider> = {
            let mut entries = self.entries.borrow_mut();
            let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *entries)
                .into_iter()
                .partition(|(existing, _)| existing.starts_with(&prefix));
            *entries = kept;
            gone.into_iter().map(|(_, provider)| provider).collect()
        };
        for provider in superseded {
            provider.drop_warm();
        }
        let resolved = ask(
            context.unported.as_ref(),
            "resolveAgentAttachments",
            vec![json!(text(agent, "id"))],
        )?;
        let created = build_provider(agent, context, executable_path, &resolved)?;
        self.entries.borrow_mut().push((key, created.clone()));
        Ok(created)
    }
}

/// `buildProvider(agent, …)`: the adapter, registered with the host.
pub fn build_provider(
    agent: &Value,
    context: &ProviderContext,
    executable_path: Option<String>,
    resolved: &Value,
) -> Outcome<BuiltProvider> {
    use core_agent_capabilities_rs::port as capabilities;
    let grant = |enabled: Result<bool, String>| enabled.map_err(Thrown);
    let enable_comment_tool = grant(capabilities::comment_tool_enabled(agent.clone()))?;
    let enable_config_tools = grant(capabilities::config_tools_enabled(agent.clone()))?;
    let enable_memory_note = grant(capabilities::memory_note_enabled(agent.clone()))?;
    let enable_full_thread = grant(capabilities::full_thread_enabled(agent.clone()))?;
    let mut eo_mcp = Map::new();
    eo_mcp.insert("serverPath".into(), json!(context.eo_mcp_server_path));
    if let Some(db_path) = context.db_path.as_deref().filter(|path| !path.is_empty()) {
        eo_mcp.insert("dbPath".into(), json!(db_path));
    }
    if enable_config_tools && !context.runtime_root.is_empty() {
        eo_mcp.insert("runtimeRoot".into(), json!(context.runtime_root));
    }
    eo_mcp.insert("enableFullThread".into(), json!(enable_full_thread));
    eo_mcp.insert("enableCommentTool".into(), json!(enable_comment_tool));
    eo_mcp.insert("enableConfigTools".into(), json!(enable_config_tools));
    eo_mcp.insert("enableMemoryNote".into(), json!(enable_memory_note));
    let mut config = agent["config"].as_object().cloned().unwrap_or_default();
    if let Some(model) = agent["model"].as_str().filter(|model| !model.is_empty()) {
        config.insert("model".into(), json!(model));
    }
    // `(directory) => adminDispatchFor(agent, adminMcp, directory)`: the grant asked per turn
    // (invariant 11).
    let admin = {
        let agent = agent.clone();
        let host = context.admin.clone();
        Rc::new(move |directory: Option<&str>| {
            admin_dispatch_for(&agent, host.as_deref(), directory)
        })
    };
    let agent_name = text(agent, "name").to_owned();
    match text(agent, "provider") {
        "codex" => {
            let stores = (
                context.mcp_server_secrets.clone(),
                context.organisation_secrets.clone(),
            );
            let server_secret = Rc::new(
                move |server_id: &str, name: &str, variables: &Map<String, Value>| {
                    let stores = SecretStores {
                        servers: stores.0.as_ref().map(SecretsHome::at),
                        organisation: stores.1.as_ref().map(SecretsHome::at),
                    };
                    codex_server_secret(stores, server_id, name, variables)
                        .map_err(|Thrown(error)| error)
                },
            );
            let options = CodexOptions {
                executable_path,
                config: Some(Value::Object(config)),
                eo_mcp: Some(Value::Object(eo_mcp)),
                attached_servers: Some(resolved["servers"].clone()),
                attached_skills: Some(resolved["skills"].clone()),
                search_hook_command_path: context.codex_search_hook_command_path.clone(),
                codex_homes: context
                    .codex_home_roots
                    .as_ref()
                    .map(|roots| json!({ "roots": roots, "agentId": text(agent, "id") })),
                search_nudge: Some(Rc::clone(&context.search_nudge)),
                admin: Some(admin),
                server_secret: Some(server_secret),
                on_unmapped_event: Some({
                    let warn = Rc::clone(&context.warn);
                    Rc::new(move |event: &Value| {
                        let named = event["method"]
                            .as_str()
                            .or_else(|| event["type"].as_str())
                            .unwrap_or_default();
                        warn(&format!("[eo] unmapped Codex event: {named}"));
                    })
                }),
                ..CodexOptions::default()
            };
            Ok(BuiltProvider::Codex(Rc::new(
                context.client.register_codex(options),
            )))
        }
        "claude" => {
            let attachment_env = context.mcp_server_secrets.clone().map(|servers| {
                let unported = Rc::clone(&context.unported);
                let organisation = context.organisation_secrets.clone();
                let agent = agent.clone();
                let warn = Rc::clone(&context.warn);
                Rc::new(move |variables: &Map<String, Value>| {
                    let stores = SecretStores {
                        servers: Some(servers.at()),
                        organisation: organisation.as_ref().map(SecretsHome::at),
                    };
                    match dispatch_environment(unported.as_ref(), &agent, stores, variables) {
                        Ok((environment, warnings)) => {
                            for warning in warnings {
                                warn(&warning);
                            }
                            environment
                        }
                        Err(Thrown(error)) => {
                            warn(&format!("[eo] {agent_name}'s attached servers' values could not be read: {error}"));
                            json!({ "env": {}, "withheld": [] })
                        }
                    }
                }) as Rc<dyn Fn(&Map<String, Value>) -> Value>
            });
            let options = ClaudeOptions {
                config: Some(Value::Object(config)),
                enable_comment_tool: Some(enable_comment_tool),
                eo_mcp: Some(Value::Object(eo_mcp)),
                executable_path,
                process_grace_ms: None,
                search_nudge: Some(Rc::clone(&context.search_nudge)),
                admin: Some(admin),
                attachment_env,
                api_key: context.api_keys.as_ref().map(|(_, read)| Rc::clone(read)),
                on_unmapped_message: Some({
                    let warn = Rc::clone(&context.warn);
                    Rc::new(move |message: &Value| {
                        warn(&format!(
                            "[eo] unmapped Claude message: {}",
                            text(message, "type")
                        ));
                    })
                }),
                run_query: None,
            };
            Ok(BuiltProvider::Claude(Rc::new(
                context.client.register_claude(options),
            )))
        }
        // Unknown or "fake": the demo provider, which takes a feature in as far as a
        // placeholder honestly can (KAN-34), and walks a preview through (EO-313).
        _ => match &context.demo {
            Some(scripts) => Ok(BuiltProvider::Demo(Rc::new(DemoProvider::new(
                context.client.clone(),
                Rc::clone(scripts),
                context.demo_provider_delay_ms,
            )))),
            None => Err(Thrown(format!(
                "No backend runs {agent_name}: its provider is \"{}\", and the demo provider is not available here.",
                text(agent, "provider")
            ))),
        },
    }
}

/// `codexHomeRootsOf(options)`.
pub fn codex_home_roots_of(root: Option<&str>, alternate: Option<&str>) -> Option<Vec<String>> {
    let root = root.filter(|root| !root.is_empty())?;
    let mut roots = vec![root.to_owned()];
    if let Some(alternate) = alternate.filter(|alternate| !alternate.is_empty()) {
        roots.push(alternate.to_owned());
    }
    Some(roots)
}

fn code_span(text: &str) -> String {
    desktop_codespan_rs::port::code_span(text.to_owned()).unwrap_or_default()
}

/// `codexHomeRefusal(choice, cardSays, agentName)` (`providers/codexHome.ts`).
pub fn codex_home_refusal(choice: &Value, card_says: &str, agent_name: &str) -> Option<String> {
    if choice["kind"] == "person" {
        return None;
    }
    let opt_out = format!(
        "Tick \"Let this agent use your own Codex setup\" on {agent_name} to run it with your own Codex home instead."
    );
    if choice["kind"] == "unavailable" {
        return Some(format!(
            "{agent_name} runs with a Codex home of its own, which carries your sign-in and saved conversations and none of your other Codex setup, and EO could not make one: {} {opt_out} Then reply here to retry.",
            text(choice, "problem")
        ));
    }
    if choice["credential"] == "absent" && card_says == "signed_in" {
        return Some(format!(
            "Codex is signed in, but not with a credential file EO can carry into {agent_name}'s own Codex home: there is nothing at {}, and Codex's configuration does not say the sign-in is in the keyring. {opt_out} Then reply here to retry.",
            code_span(text(choice, "credentialPath"))
        ));
    }
    None
}

/// `agentsWithCodexHomes(agents)`: the Codex agents that keep a home of their own.
pub fn agents_with_codex_homes(agents: &Value) -> Vec<String> {
    agents
        .as_array()
        .into_iter()
        .flatten()
        .filter(|agent| {
            agent["provider"] == "codex"
                && agent["deletedAt"].is_null()
                && agent["config"]["inheritAmbientConfig"] != true
        })
        .map(|agent| text(agent, "id").to_owned())
        .collect()
}

/// `keep(agentId, itemId)` of `sweepUnusedCodexHomes`: the agent keeps a home at all, and the
/// item is live — asked afresh of every home.
pub fn codex_home_kept(unported: &dyn Unported, agent_id: &str, item_id: Option<&str>) -> bool {
    let agents = ask(unported, "listAgents", Vec::new()).unwrap_or(Value::Null);
    if !agents_with_codex_homes(&agents)
        .iter()
        .any(|id| id == agent_id)
    {
        return false;
    }
    match item_id {
        None => true,
        Some(item) => ask(unported, "isItemLive", vec![json!(item)]).is_ok_and(|live| live == true),
    }
}

/// `sweepUnusedCodexHomes(db, roots)`: never fails; a failure is said and swallowed.
pub async fn sweep_unused_codex_homes(
    client: &ProviderHostClient,
    unported: Rc<dyn Unported>,
    roots: &[String],
) -> Option<String> {
    let keep = Rc::new(move |agent_id: &str, item_id: Option<&str>| {
        codex_home_kept(unported.as_ref(), agent_id, item_id)
    });
    match client.sweep_codex_homes(roots, keep).await {
        Ok(_) => None,
        Err(error) => {
            let said = format!("[eo] could not sweep unused Codex homes: {error}");
            eprintln!("{said}");
            Some(said)
        }
    }
}

/// `codexHomePreflight(agent, db, roots, cardSays, { itemId })`: the item's home made ready in
/// the host, unused homes swept, and a refusal where the dispatch would run signed out while
/// the Runtimes card says signed in. `{ ok, reason? }`; `Err` is what the choice threw.
pub async fn codex_home_preflight(
    client: &ProviderHostClient,
    unported: Rc<dyn Unported>,
    agent: &Value,
    roots: &[String],
    card_says: impl std::future::Future<Output = String>,
    item_id: Option<&str>,
) -> Result<Value, String> {
    let choice = client
        .codex_home_choice(roots, text(agent, "id"), item_id)
        .await?;
    sweep_unused_codex_homes(client, unported, roots).await;
    let says = card_says.await;
    Ok(
        match codex_home_refusal(&choice, &says, text(agent, "name")) {
            None => json!({ "ok": true }),
            Some(reason) => json!({ "ok": false, "reason": reason }),
        },
    )
}
