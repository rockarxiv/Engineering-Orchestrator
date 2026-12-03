//! A runtime's status (`runtimeStatus`, `runtimeStatusWithAuth` in `ipc/runtimeCommands.ts`), and
//! what it reads: where the executable is (`runtimes/resolve.ts`), the two preferences, the agents
//! and runs on the provider, whether EO holds Claude's key (`runtimes/apiKey.ts`), and whether the
//! person's Codex keeps its sign-in in the keyring (`providers/codexHome.ts`, EO-378). Also the
//! two preference writes that act on what is on disk without fetching anything: enable or disable,
//! and remove.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::Inner;
use super::catalog::{CLAUDE_SDK, Runtime, install_directory};
use crate::ported::js;
use crate::ported::js_trim;
use crate::ported::secrets::OsCrypt;

/// `ResolvedRuntime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// `configured`, `cache` or `absent`.
    pub source: &'static str,
    pub path: Option<String>,
    pub version: Option<String>,
}

const ABSENT: Resolved = Resolved {
    source: "absent",
    path: None,
    version: None,
};

/// A directory's entries as Node's `readdirSync` lists them: libuv sorts `scandir`'s answer
/// byte-wise. `None` when it cannot be read.
pub(crate) fn read_dir_sorted(directory: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    let mut entries = std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| {
        a.file_name()
            .as_encoded_bytes()
            .cmp(b.file_name().as_encoded_bytes())
    });
    Ok(entries)
}

/// The text of a path, as Node holds one.
pub(crate) fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `findBinary(directory, name, depth)`: the files of a directory first, then its directories,
/// depth-limited, Codex burying its binary under `vendor/<triple>/bin/`.
fn find_binary(directory: &Path, name: &str, depth: i32) -> Option<PathBuf> {
    if depth < 0 || !directory.exists() {
        return None;
    }
    let entries = read_dir_sorted(directory).ok()?;
    for entry in &entries {
        let full = directory.join(entry.file_name());
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry.file_name() == name
            && eo_process::sys::executable(&full)
        {
            return Some(full);
        }
    }
    for entry in &entries {
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && let Some(found) = find_binary(&directory.join(entry.file_name()), name, depth - 1)
        {
            return Some(found);
        }
    }
    None
}

/// The settings each provider keeps: `runtimes.autoUpdate.<provider>` (the download consent) and
/// `runtimes.enabled.<provider>`.
pub(crate) fn consent_key(runtime: Runtime) -> String {
    format!("runtimes.autoUpdate.{}", runtime.id())
}

pub(crate) fn enabled_key(runtime: Runtime) -> String {
    format!("runtimes.enabled.{}", runtime.id())
}

/// `cachePrefixes(provider)`.
pub(crate) fn cache_prefixes(runtime: Runtime) -> Vec<String> {
    match runtime {
        Runtime::Claude => vec!["claude@".into(), format!("{}@", CLAUDE_SDK.id)],
        Runtime::Codex => vec!["codex@".into()],
    }
}

/// An agent as these reads need one.
pub(crate) struct Agent {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub enabled: bool,
    pub config: Value,
}

/// A queued or running run.
struct ActiveRun {
    agent_id: Option<String>,
    provider: Option<String>,
    runtime_source: Option<String>,
}

/// `configuredExecutablePath(config)`.
pub(crate) fn configured_executable_path(config: &Value) -> Option<String> {
    match config.get("executablePath") {
        Some(Value::String(path)) if !js_trim(path).is_empty() => Some(path.clone()),
        _ => None,
    }
}

/// `providerOf(value)`: `claude-sdk` is Claude's.
pub(crate) fn provider_of(value: &str) -> Option<Runtime> {
    match value {
        "codex" => Some(Runtime::Codex),
        "claude" => Some(Runtime::Claude),
        _ if value == CLAUDE_SDK.id => Some(Runtime::Claude),
        _ => None,
    }
}

/// Whether the person's Codex keeps its sign-in in the keyring (`signInIsInKeyring`, read off
/// `personCodexHome()`'s `config.toml`).
pub(crate) fn codex_sign_in_in_keyring(named: Option<&Path>) -> bool {
    let home = match named {
        Some(home) => home.to_path_buf(),
        None => person_codex_home(),
    };
    let Ok(text) = std::fs::read_to_string(home.join("config.toml")) else {
        return false;
    };
    let store = credential_store(&text);
    store == "keyring" || store == "auto"
}

/// `personCodexHome()`: `$CODEX_HOME`, resolved, or `~/.codex`.
fn person_codex_home() -> PathBuf {
    match std::env::var("CODEX_HOME")
        .ok()
        .map(|named| js_trim(&named).to_owned())
    {
        Some(named) if !named.is_empty() => {
            let path = PathBuf::from(&named);
            if path.is_absolute() {
                path
            } else {
                std::env::current_dir().unwrap_or_default().join(path)
            }
        }
        _ => home_dir().join(".codex"),
    }
}

/// `os.homedir()`: `$HOME` where it is set.
fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// `codexCredentialStore`: a top-level `cli_auth_credentials_store`, before the first table.
fn credential_store(text: &str) -> String {
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let start = line.trim_start_matches(crate::ported::is_js_space);
        if start.starts_with('[') {
            break;
        }
        let Some(rest) = start.strip_prefix("cli_auth_credentials_store") else {
            continue;
        };
        let rest = rest.trim_start_matches(crate::ported::is_js_space);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches(crate::ported::is_js_space);
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let body = &rest[quote.len_utf8()..];
        let Some(end) = body.find(['"', '\'']) else {
            continue;
        };
        return js_trim(&body[..end]).to_lowercase();
    }
    "file".into()
}

impl Inner {
    /// `resolveRuntime({ spec, root, configuredPath, managedEnabled })`.
    pub(crate) fn resolve(
        &self,
        runtime: Runtime,
        configured: Option<&str>,
        managed_enabled: bool,
    ) -> Resolved {
        if let Some(path) = configured.filter(|path| !path.is_empty()) {
            return Resolved {
                source: "configured",
                path: Some(path.to_owned()),
                version: None,
            };
        }
        if !managed_enabled {
            return ABSENT;
        }
        if let Some(pinned) = runtime.version_for(self.platform, self.arch) {
            let directory = install_directory(&self.root(), runtime, &pinned);
            if let Some(found) = find_binary(&directory, runtime.binary_name(self.platform), 6) {
                return Resolved {
                    source: "cache",
                    path: Some(path_text(&found)),
                    version: Some(pinned),
                };
            }
        }
        ABSENT
    }

    /// A setting's stored JSON, `None` with no row.
    pub(crate) fn setting(&self, key: &str) -> Result<Option<Value>, String> {
        self.deps.store.setting(key)
    }

    pub(crate) fn set_setting(&self, key: &str, value: &Value) -> Result<(), String> {
        let writer = &self.deps.writer;
        writer.write(|transaction| writer.set_setting(transaction, key, value))
    }

    pub(crate) fn clear_setting(&self, key: &str) -> Result<(), String> {
        self.deps.writer.write(|transaction| {
            transaction.execute("DELETE FROM app_settings WHERE key = ?1", [key])?;
            Ok(())
        })
    }

    /// `hasManagedCache(root, provider)`.
    fn has_managed_cache(&self, runtime: Runtime) -> bool {
        let prefixes = cache_prefixes(runtime);
        read_dir_sorted(&self.root()).is_ok_and(|entries| {
            entries.iter().any(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                prefixes.iter().any(|prefix| name.starts_with(prefix))
                    && !name.ends_with(".partial")
            })
        })
    }

    /// `automaticUpdates(context, provider)`: the consent, inferred (and written down) from a
    /// managed copy on disk when nobody has said.
    pub(crate) fn automatic_updates(&self, runtime: Runtime) -> Result<Value, String> {
        let key = consent_key(runtime);
        if let Some(existing) = self.setting(&key)?.filter(|value| !value.is_null()) {
            return Ok(existing);
        }
        let inferred = self.has_managed_cache(runtime);
        if inferred {
            self.set_setting(&key, &Value::Bool(true))?;
        }
        Ok(Value::Bool(inferred))
    }

    /// `setAutomaticUpdates(context, provider, enabled)`.
    pub(crate) fn set_consent(&self, runtime: Runtime, enabled: bool) -> Result<(), String> {
        self.set_setting(&consent_key(runtime), &Value::Bool(enabled))
    }

    /// `managedRuntimeEnabled(context, provider)`: the stored value, `true` with none.
    pub(crate) fn managed_enabled(&self, runtime: Runtime) -> Result<Value, String> {
        Ok(self
            .setting(&enabled_key(runtime))?
            .unwrap_or(Value::Bool(true)))
    }

    /// `listAgents(db)`.
    pub(crate) fn agents(&self) -> Result<Vec<Agent>, String> {
        self.deps.store.read(|connection| {
            let mut statement = connection.prepare("SELECT * FROM agents")?;
            let rows = statement.query_map([], |row| {
                let config: String = row.get("config")?;
                Ok(Agent {
                    id: row.get("id")?,
                    name: row.get("name")?,
                    provider: row.get("provider")?,
                    enabled: js::drizzle_bool(row.get_ref("enabled")?),
                    config: serde_json::from_str(&config).unwrap_or(Value::Null),
                })
            })?;
            rows.collect()
        })
    }

    /// `listActiveRuns(db)`, as drizzle asks for it.
    fn active_runs(&self) -> Result<Vec<ActiveRun>, String> {
        self.deps.store.read(|connection| {
            let mut statement =
                connection.prepare("SELECT * FROM runs WHERE status IN ('queued', 'running')")?;
            let rows = statement.query_map([], |row| {
                Ok(ActiveRun {
                    agent_id: row.get("agent_id")?,
                    provider: row.get("provider")?,
                    runtime_source: row.get("runtime_source")?,
                })
            })?;
            rows.collect()
        })
    }

    /// `activeManagedRuns(context, provider)`: queued or running work on EO's managed copy, each
    /// with its agent's name, or `None` for an agent since deleted.
    pub(crate) fn active_managed_runs(
        &self,
        runtime: Runtime,
    ) -> Result<Vec<Option<String>>, String> {
        let agents = self.agents()?;
        let by_id: HashMap<&str, &Agent> = agents
            .iter()
            .map(|agent| (agent.id.as_str(), agent))
            .collect();
        Ok(self
            .active_runs()?
            .into_iter()
            .filter_map(|run| {
                let agent = run.agent_id.as_deref().and_then(|id| by_id.get(id));
                let provider = run
                    .provider
                    .as_deref()
                    .or_else(|| agent.map(|agent| agent.provider.as_str()));
                if provider != Some(runtime.id()) {
                    return None;
                }
                let managed = match run.runtime_source.as_deref() {
                    Some(source) => source == "managed",
                    None => agent
                        .is_none_or(|agent| configured_executable_path(&agent.config).is_none()),
                };
                managed.then(|| agent.map(|agent| agent.name.clone()))
            })
            .collect())
    }

    /// The Claude key's file (`runtime-claude-api-key.bin`, beside the Jira tokens).
    pub(crate) fn key_file(&self) -> PathBuf {
        self.deps
            .user_data
            .join("credentials")
            .join("runtime-claude-api-key.bin")
    }

    fn crypt(&self) -> OsCrypt {
        OsCrypt::from_keychain(&self.deps.keychain)
    }

    /// `readApiKey(options, "claude")`: unreadable is the same as absent.
    pub(crate) fn read_api_key(&self) -> Option<String> {
        let encrypted = std::fs::read(self.key_file()).ok()?;
        self.crypt().decrypt_string(&encrypted).ok()
    }

    /// `storeApiKey(options, "claude", key)`, or why it could not.
    pub(crate) fn store_api_key(&self, key: &str) -> Result<(), String> {
        let crypt = self.crypt();
        if !crypt.is_available() {
            return Err("This machine has no OS keychain available, so EO cannot store an API key safely. \
                On Linux that usually means no keyring is running (gnome-keyring or kwallet). \
                Signing in through the Anthropic Console works without one — the Claude CLI keeps that credential itself."
                .to_owned());
        }
        let file = self.key_file();
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        let encrypted = crypt.encrypt_string(key).map_err(str::to_owned)?;
        write_private(&file, &encrypted).map_err(|error| error.to_string())
    }

    /// `clearApiKey(options, "claude")`: whether there was one.
    pub(crate) fn clear_api_key(&self) -> Result<bool, String> {
        let had = self.read_api_key().is_some();
        match std::fs::remove_file(self.key_file()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        Ok(had)
    }

    /// `storedKeyFor(context, provider)`.
    pub(crate) fn stored_key_for(&self, runtime: Runtime) -> bool {
        runtime == Runtime::Claude && self.read_api_key().is_some()
    }

    /// `authTarget(context, provider, input)`: the binary dispatch would run, the agent's own
    /// when one is named.
    pub(crate) fn auth_target(
        &self,
        runtime: Runtime,
        executable_path: Option<&str>,
    ) -> Result<Option<String>, String> {
        let enabled = js::truthy(&self.managed_enabled(runtime)?);
        Ok(self.resolve(runtime, executable_path, enabled).path)
    }

    /// `componentsFor(context, provider)`: the managed copy, and Claude's SDK beside it.
    pub(crate) fn components(&self, runtime: Runtime) -> (Resolved, Vec<Value>) {
        let cli = self.resolve(runtime, None, true);
        let mut components = vec![json!({
            "id": runtime.id(),
            "label": format!("{} CLI", runtime.label()),
            "version": runtime.version_for(self.platform, self.arch).unwrap_or_else(|| runtime.version().to_owned()),
            "installed": cli.source == "cache" || cli.source == "configured",
            "packageName": runtime.package_for(self.platform, self.arch),
        })];
        if runtime == Runtime::Claude {
            components.push(json!({
                "id": CLAUDE_SDK.id,
                "label": CLAUDE_SDK.label,
                "version": CLAUDE_SDK.version,
                "installed": CLAUDE_SDK.resolve(&self.root()).is_some(),
                "packageName": CLAUDE_SDK.packages[0].name,
            }));
        }
        (cli, components)
    }

    /// Whether every component is installed.
    pub(crate) fn complete(&self, runtime: Runtime) -> bool {
        self.components(runtime)
            .1
            .iter()
            .all(|component| component["installed"] == Value::Bool(true))
    }

    /// `runtimeStatus(context, { provider, executablePath })`: `{ runtime }`, its auth the cached
    /// answer only.
    pub(crate) fn status(
        &self,
        provider: &str,
        executable_path: Option<&str>,
    ) -> Result<Value, String> {
        let Some(runtime) = provider_of(provider) else {
            return Ok(json!({ "runtime": null }));
        };
        let (resolved, components) = self.components(runtime);
        let ready = components
            .iter()
            .all(|component| component["installed"] == Value::Bool(true));
        let update = self.updates.borrow().get(&runtime).cloned();
        let consent = self.automatic_updates(runtime)?;
        let enabled = self.managed_enabled(runtime)?;
        let state = if !js::truthy(&enabled) && resolved.source == "cache" {
            "disabled"
        } else if let Some(update) = &update {
            update.state
        } else if ready {
            "ready"
        } else if js::truthy(&consent) {
            "updating"
        } else {
            "needs_consent"
        };
        let used_by: Vec<Value> = self
            .agents()?
            .into_iter()
            .filter(|agent| agent.provider == runtime.id())
            .map(|agent| json!({ "id": agent.id, "name": agent.name, "enabled": agent.enabled }))
            .collect();
        let target = self.auth_target(runtime, executable_path)?;
        let auth = self.auth.cached(
            runtime,
            target.as_deref(),
            self.stored_key_for(runtime),
            self.now(),
        );
        let mut status = Map::new();
        status.insert("id".into(), runtime.id().into());
        status.insert("label".into(), runtime.label().into());
        status.insert("publisher".into(), runtime.publisher().into());
        status.insert("termsUrl".into(), runtime.terms_url().into());
        status.insert("source".into(), resolved.source.into());
        status.insert("path".into(), json!(resolved.path));
        status.insert("version".into(), json!(resolved.version));
        status.insert(
            "packageName".into(),
            json!(runtime.package_for(self.platform, self.arch)),
        );
        status.insert(
            "packageVersion".into(),
            json!(runtime.version_for(self.platform, self.arch)),
        );
        status.insert("state".into(), state.into());
        status.insert("enabled".into(), enabled);
        status.insert("auth".into(), auth);
        status.insert("automaticUpdates".into(), consent);
        status.insert(
            "problem".into(),
            json!(update.and_then(|update| update.problem)),
        );
        status.insert("usedBy".into(), Value::Array(used_by));
        status.insert("components".into(), Value::Array(components));
        if runtime == Runtime::Codex && codex_sign_in_in_keyring(self.deps.codex_home.as_deref()) {
            status.insert("codexSignInInKeyring".into(), Value::Bool(true));
        }
        Ok(json!({ "runtime": Value::Object(status) }))
    }

    /// `runtimeStatus` for one managed provider: the `runtime` alone.
    pub(crate) fn runtime_of(&self, runtime: Runtime) -> Result<Value, String> {
        Ok(self.status(runtime.id(), None)?["runtime"].take())
    }

    /// `runtimeStatusWithAuth`: the status, and the one fact only the binary can give.
    pub(crate) async fn status_with_auth(&self, args: &Value) -> Result<Value, String> {
        let provider = args["provider"].as_str().unwrap_or_default();
        let executable_path = args["executablePath"].as_str();
        let mut status = self.status(provider, executable_path)?;
        let Some(runtime) = provider_of(provider) else {
            return Ok(status);
        };
        if status["runtime"].is_null() {
            return Ok(status);
        }
        let target = self.auth_target(runtime, executable_path)?;
        let stored_key = self.stored_key_for(runtime);
        let Some(core) = self.core.upgrade() else {
            return Err("EO's core has stopped".into());
        };
        let asked = self.auth.runtime_auth(runtime, target, stored_key, &core);
        drop(core);
        status["runtime"]["auth"] = asked.await;
        Ok(status)
    }

    /// `setRuntimeEnabled`: a disable is refused while queued or running work uses the managed
    /// copy; then the preference, announced.
    pub(crate) fn set_enabled(&self, args: &Value) -> Result<Value, String> {
        let runtime = provider_of(args["provider"].as_str().unwrap_or_default())
            .ok_or("not a managed provider")?;
        let enabled = args["enabled"].as_bool().unwrap_or(false);
        if !enabled {
            let mut active: Vec<String> = Vec::new();
            for name in self.active_managed_runs(runtime)?.into_iter().flatten() {
                if !active.contains(&name) {
                    active.push(name);
                }
            }
            if !active.is_empty() {
                return Ok(json!({
                    "ok": false,
                    "runtime": self.runtime_of(runtime)?,
                    "problem": format!(
                        "{} cannot be disabled while queued or running work is using EO's managed copy ({}).",
                        runtime.label(),
                        active.join(", ")
                    ),
                }));
            }
        }
        self.set_setting(&enabled_key(runtime), &Value::Bool(enabled))?;
        self.changed(runtime);
        let answer = json!({ "ok": true, "runtime": self.runtime_of(runtime)?, "problem": null });
        // The handler's: every window's status just went stale, and the engine's view of what
        // it may dispatch.
        self.deps.writer.push("config:changed", json!({}));
        self.state_changed();
        Ok(answer)
    }

    /// `managedDirectories(root, provider)`: every directory EO made for this provider, partial
    /// ones included; a root that does not exist holds none.
    fn managed_directories(&self, runtime: Runtime) -> Result<Vec<PathBuf>, String> {
        let root = self.root();
        let entries = match read_dir_sorted(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(super::install::node_fs_error(&error, "scandir", &root)),
        };
        let prefixes = cache_prefixes(runtime);
        Ok(entries
            .iter()
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                prefixes.iter().any(|prefix| name.starts_with(prefix))
            })
            .map(|entry| root.join(entry.file_name()))
            .collect())
    }

    /// `removeManagedRuntime`: refused while an agent is configured for the provider, while work
    /// runs on the managed copy, or while an update unpacks; otherwise the consent revoked before
    /// the first file goes.
    pub(crate) fn remove(&self, args: &Value) -> Result<Value, String> {
        let runtime = provider_of(args["provider"].as_str().unwrap_or_default())
            .ok_or("not a managed provider")?;
        let label = runtime.label();
        let fail = |problem: String| -> Result<Value, String> {
            Ok(json!({ "ok": false, "runtime": self.runtime_of(runtime)?, "problem": problem }))
        };
        let configured: Vec<Agent> = self
            .agents()?
            .into_iter()
            .filter(|agent| agent.provider == runtime.id())
            .collect();
        if !configured.is_empty() {
            let names = configured
                .iter()
                .map(|agent| {
                    if agent.enabled {
                        agent.name.clone()
                    } else {
                        format!("{} (disabled)", agent.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            return fail(format!(
                "{label} cannot be removed while agents are configured for it ({names}). Point them at another backend, or delete them, and try again."
            ));
        }
        let busy = self.active_managed_runs(runtime)?;
        if !busy.is_empty() {
            let mut names: Vec<String> = Vec::new();
            for name in busy.iter().flatten() {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
            let who = if names.is_empty() {
                format!(
                    "{} run{} whose agent has since been deleted",
                    busy.len(),
                    if busy.len() == 1 { "" } else { "s" }
                )
            } else {
                names.join(", ")
            };
            return fail(format!(
                "{label} cannot be removed while queued or running work is using EO's managed copy ({who})."
            ));
        }
        if self.in_flight.borrow().contains_key(&runtime) {
            return fail(format!(
                "{label} is being updated right now. Wait for that to finish, then remove it."
            ));
        }
        let directories = match self.managed_directories(runtime) {
            Ok(directories) => directories,
            Err(problem) => {
                self.changed(runtime);
                return fail(format!(
                    "EO could not read its managed runtime folder ({}): {problem}. Nothing was removed, and {label} still reports whatever is on disk.",
                    path_text(&self.root())
                ));
            }
        };
        self.set_consent(runtime, false)?;
        let mut failures = Vec::new();
        for directory in &directories {
            if let Err(error) = super::install::remove_all(directory) {
                failures.push(format!(
                    "{} ({error})",
                    directory
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
            }
        }
        if !failures.is_empty() {
            self.changed(runtime);
            return fail(format!(
                "EO could not delete every {label} file: {}. Automatic updates are off, and the runtime now reports whatever is still on disk.",
                failures.join("; ")
            ));
        }
        self.clear_setting(&enabled_key(runtime))?;
        self.updates.borrow_mut().remove(&runtime);
        self.changed(runtime);
        let answer = json!({ "ok": true, "runtime": self.runtime_of(runtime)?, "problem": null });
        self.deps.writer.push("config:changed", json!({}));
        self.state_changed();
        Ok(answer)
    }

    /// `removeRuntimeApiKey`: Codex's is the CLI's and is refused; Claude's forgotten, and the
    /// runtime goes back to saying what its binary says.
    pub(crate) fn remove_api_key(&self, args: &Value) -> Result<Value, String> {
        if args["provider"] == "codex" {
            return Ok(json!({
                "ok": false,
                "removed": false,
                "problem": "EO holds no Codex key — the key you gave it went to the Codex CLI, which stores it. Start a new Codex sign-in to replace it.",
            }));
        }
        let removed = self.clear_api_key()?;
        self.invalidate_and_announce(Some(Runtime::Claude));
        if removed {
            self.deps.writer.push("config:changed", json!({}));
        }
        Ok(json!({ "ok": true, "removed": removed, "problem": null }))
    }
}

/// `writeFileSync(file, bytes, { mode: 0o600 })`: the mode a new file is made with.
fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(file)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_credential_store_is_read_before_the_first_table() {
        assert_eq!(
            credential_store("cli_auth_credentials_store = \"keyring\"\n"),
            "keyring"
        );
        assert_eq!(
            credential_store("  cli_auth_credentials_store='AUTO'"),
            "auto"
        );
        assert_eq!(
            credential_store("[x]\ncli_auth_credentials_store = \"keyring\"\n"),
            "file"
        );
        assert_eq!(credential_store("model = \"x\"\r\n"), "file");
    }

    #[test]
    fn claude_sdk_is_claude_s() {
        assert_eq!(provider_of("claude-sdk"), Some(Runtime::Claude));
        assert_eq!(provider_of("fake"), None);
    }

    #[test]
    fn an_executable_path_is_the_agent_s_when_it_has_text() {
        assert_eq!(
            configured_executable_path(&json!({ "executablePath": " /x " })).as_deref(),
            Some(" /x ")
        );
        assert_eq!(
            configured_executable_path(&json!({ "executablePath": "  " })),
            None
        );
        assert_eq!(configured_executable_path(&json!({})), None);
    }
}
