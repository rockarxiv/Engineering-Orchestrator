//! The secrets the backend keeps encrypted (`secrets/`, `osCrypt.ts`), read and written in
//! Rust with the same keys (`apps/shell/src/keychain`), and the channels that depend on them
//! (`src/ported/PORTING.md`): module secrets, environment variables, MCP-server secrets.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; the reasons for
//! any left with the backend are recorded here.
//!
//! The store is [`OsCrypt`], `secrets/osCrypt.ts` exactly: Chromium's os_crypt formats with the
//! keys the shell found and sends the backend in `hello` (apps/shell/LINK.md, "The keychain"). linux and
//! darwin are `v10`/`v11` and AES-128-CBC with PKCS#7 and an IV of sixteen spaces; win32 is
//! `v10`, a 12-byte nonce, AES-256-GCM and its 16-byte tag. Electron's own words are kept for
//! each failure, and `available` is the keychain's: Electron reports linux's `basic_text`
//! unavailable (EO never calls `setUsePlainTextEncryption`), and then nothing is encrypted or
//! decrypted at all — which the channels answer as the backend does, a refusal to store and an
//! `unreadable` for what is stored.
//!
//! The AES (CBC and GCM) and the SHA-256 that names a step's directory are the RustCrypto
//! crates' (`aes`, `cbc`, `aes-gcm`, `sha2`), held to Electron's ciphertexts and Node's.
//!
//! Ported (each a file under userData and the rows it reads, as the backend's own write leaves
//! them; none pushes, none announces):
//!
//! - `moduleSecrets:list`, `moduleSecrets:set`, `moduleSecrets:clear`, `moduleSecrets:reveal`
//!   (`ipc/moduleSecretCommands.ts` over `modules/secrets.ts`): `<userData>/module-secrets`, a
//!   step's scope in `steps/<sha256 of its id>`, each name a `secret-<name>.bin` (os_crypt) or a
//!   `reference-<name>.json` (`{"variable": …}`, in the clear), and the organisation's names in
//!   `<userData>/organisation-secrets` (`policy/organisationSecrets.ts`). A step is known when
//!   `pipeline_steps` has its row (`getStep`, whose JSON columns are parsed). A reference
//!   resolves against EO's own environment as `process.env[variable]` reads it — the backend is
//!   the shell's child and inherits it unchanged, and changes none of it — and, as there, a name
//!   `Object.prototype` has (`toString`, `__proto__`, …) reads as set when no variable is.
//! - `environmentVariables:list`, `environmentVariables:set`, `environmentVariables:clear`
//!   (`ipc/environmentVariableCommands.ts`): `variable-<name>.json` (`{"value": …}`) in the same
//!   scopes, written beside and renamed over.
//! - `mcpServers:setSecret`, `mcpServers:clearSecret`, `mcpServers:revealSecret`
//!   (`ipc/mcpServerCommands.ts` over `mcp/serverSecrets.ts`): `<userData>/mcp-server-secrets/
//!   <server id>/secret-<name>.bin`, for a server `mcp_servers` has (`getMcpServer`, whose JSON
//!   columns are parsed), refused on a keychain that is unavailable or `basic_text`.
//!
//! A path the store refuses to build (a name or a server id that cannot be one) is thrown by
//! the TypeScript, and answered here as the backend the recordings come from answers it:
//! `String(error)`, the deterministic `Error: refusing to build a secret path from "<name>"`,
//! as is the one encryption failure the backend throws (`Error while encrypting …`). An error
//! from the file system itself (a directory where a file must be written) is thrown there with
//! Node's message and the path, which this does not reproduce: it answers `Internal error`, as a
//! packaged backend does, and leaves the files as Node would. The MCP store catches both of its
//! own and answers them with a sentence, here too.
//!
//! Left with the backend: none of the candidates.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::store::Store;
use super::write::Writer;
use crate::link::Keychain;
use crate::router::{Answer, Request, Router};

/// What the backend's secret store is built from: the os_crypt keys the shell found in the
/// keychain (the same ones `hello` hands the backend) and the data directory its files live in.
pub struct Secrets {
    pub keychain: Keychain,
    pub user_data: PathBuf,
}

pub const CHANNELS: [&str; 10] = [
    "moduleSecrets:list",
    "moduleSecrets:set",
    "moduleSecrets:clear",
    "moduleSecrets:reveal",
    "environmentVariables:list",
    "environmentVariables:set",
    "environmentVariables:clear",
    "mcpServers:setSecret",
    "mcpServers:clearSecret",
    "mcpServers:revealSecret",
];

/// EO's own environment, as `process.env[name]` reads it: the variable's value, or `None`.
pub type Environment = Arc<dyn Fn(&str) -> Option<OsString> + Send + Sync>;

pub fn register(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
) -> Router {
    let environment: Environment = Arc::new(|name: &str| {
        // `var_os` refuses these; no variable has such a name.
        if name.is_empty() || name.contains(['=', '\0']) {
            None
        } else {
            std::env::var_os(name)
        }
    });
    register_with(router, store, writer, secrets, environment)
}

/// [`register`], with the environment a reference resolves against given rather than read.
pub fn register_with(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
    environment: Environment,
) -> Router {
    // Nothing here writes the database.
    let _ = writer;
    let context = Arc::new(Context {
        store,
        secrets,
        environment,
    });
    let mut router = router;
    for channel in CHANNELS {
        let context = Arc::clone(&context);
        router = router.with(channel, move |request: Request| -> Answer {
            super::ready(context.answer(&request))
        });
    }
    router
}

// ── The handlers ───────────────────────────────────────────────────

struct Context {
    store: Arc<Store>,
    secrets: Arc<Secrets>,
    environment: Environment,
}

/// Why a handler did not answer.
enum Fault {
    /// What the TypeScript throws, as `String(error)` says it.
    Thrown(String),
    /// What it throws with a message this does not reproduce (Node's or V8's own).
    Internal(String),
}

type Handled = Result<Value, Fault>;

impl Context {
    fn answer(&self, request: &Request) -> Value {
        let payload = request.payload.as_ref();
        let channel = request.channel.as_str();
        let handled = match channel {
            "moduleSecrets:list" => check_scope(payload).map(|step| self.list_module_secrets(step)),
            "moduleSecrets:set" => {
                check_set_secret(payload).map(|input| self.set_module_secret(input))
            }
            "moduleSecrets:clear" => {
                check_clear(payload).map(|(name, step)| self.clear_module_secret(&name, step))
            }
            "moduleSecrets:reveal" => {
                check_reveal(payload).map(|(name, step)| self.reveal_module_secret(&name, step))
            }
            "environmentVariables:list" => {
                check_scope(payload).map(|step| self.list_variables(step))
            }
            "environmentVariables:set" => check_set_variable(payload)
                .map(|(name, value, step)| self.set_variable(&name, &value, step)),
            "environmentVariables:clear" => {
                check_clear(payload).map(|(name, step)| self.clear_variable(&name, step))
            }
            "mcpServers:setSecret" => check_server_value(payload)
                .map(|(server, name, value)| self.set_server_secret(&server, &name, &value)),
            "mcpServers:clearSecret" => check_server_name(payload)
                .map(|(server, name)| self.clear_server_secret(&server, &name)),
            "mcpServers:revealSecret" => check_server_name(payload)
                .map(|(server, name)| self.reveal_server_secret(&server, &name)),
            other => Err(vec![format!("{other} is not a secrets channel")]),
        };
        match handled {
            Err(issues) => super::refused(channel, issues),
            Ok(Ok(data)) => super::ok(data),
            Ok(Err(Fault::Thrown(message))) => {
                json!({ "ok": false, "error": { "message": message } })
            }
            Ok(Err(Fault::Internal(detail))) => {
                eprintln!("[eo-shell] {channel} failed: {detail}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        }
    }

    fn crypt(&self) -> OsCrypt {
        OsCrypt::from_keychain(&self.secrets.keychain)
    }

    fn modules(&self) -> ModuleStore<'_> {
        ModuleStore {
            directory: self.secrets.user_data.join("module-secrets"),
            crypt: self.crypt(),
            environment: &self.environment,
        }
    }

    /// `knownStep`: the step's id when `pipeline_steps` has its row (`getStep`, which parses the
    /// row's JSON columns as drizzle reads them).
    fn known_step(&self, step: Option<&str>) -> Result<Option<String>, Fault> {
        let Some(step) = step else { return Ok(None) };
        let row: Option<[Sql; 3]> = self
            .store
            .read(|connection| {
                let mut statement = connection.prepare_cached(
                    "SELECT inputs, results, brief FROM pipeline_steps WHERE id = ?1",
                )?;
                let mut rows = statement
                    .query_map([step], |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]))?;
                rows.next().transpose()
            })
            .map_err(Fault::Internal)?;
        let Some(columns) = row else { return Ok(None) };
        for column in &columns {
            json_column(column).map_err(Fault::Internal)?;
        }
        Ok(Some(step.to_owned()))
    }

    // `listModuleSecrets`.
    fn list_module_secrets(&self, step: Option<String>) -> Handled {
        let step = self.known_step(step.as_deref())?;
        let modules = self.modules();
        let names = modules.list_secret_names(None);
        let overrides = step
            .as_deref()
            .map_or_else(Vec::new, |step| modules.list_secret_names(Some(step)));
        let organisation = self.organisation_names()?;
        let mut references: Vec<Value> = modules
            .list_references(None)
            .into_iter()
            .map(|reference| reference.listed("shared"))
            .collect();
        if let Some(step) = step.as_deref() {
            references.extend(
                modules
                    .list_references(Some(step))
                    .into_iter()
                    .map(|reference| reference.listed("step")),
            );
        }
        let stored_step = step
            .as_deref()
            .map_or_else(Vec::new, |step| modules.list_stored_names(Some(step)));
        Ok(json!({
            "names": names,
            "overrides": overrides,
            "organisation": organisation,
            "references": references,
            "stored": { "shared": modules.list_stored_names(None), "step": stored_step },
        }))
    }

    // `setModuleSecret`.
    fn set_module_secret(&self, input: SetSecret) -> Handled {
        if let Some(step) = input.step.as_deref()
            && self.known_step(Some(step))?.is_none()
        {
            return Ok(secret_saved(
                Some(
                    "Publish the pipeline first — a value can only be set on a step that has been saved.",
                ),
                None,
            ));
        }
        if input.value.is_none() == input.reference.is_none() {
            return Ok(secret_saved(
                Some(
                    "Give either a value to store or a reference to one of EO's environment variables — one of the two, not both.",
                ),
                None,
            ));
        }
        let step = self.known_step(input.step.as_deref())?;
        let modules = self.modules();
        let scope = step.as_deref();
        if modules.has_variable(&input.name, scope)? {
            let problem = format!(
                "{name} is already in the {ENVIRONMENT_VARIABLES_LIST} list{for_step}. A name is a secret or an environment variable, never both — remove it from {ENVIRONMENT_VARIABLES_LIST} first to make it a secret.",
                name = input.name,
                for_step = if scope.is_none() {
                    ""
                } else {
                    " for this step"
                },
            );
            return Ok(secret_saved(Some(&problem), None));
        }
        let before = modules.read_entry(&input.name, scope)?;
        if let Some(variable) = input.reference {
            modules.store_reference(
                &input.name,
                variable.as_deref().unwrap_or(&input.name),
                scope,
            )?;
            let replaced = matches!(before, Entry::Value(_) | Entry::Unreadable).then_some("value");
            return Ok(secret_saved(None, replaced));
        }
        let value = input.value.unwrap_or_default();
        if let Err(reason) = modules.store_secret(&input.name, &value, scope)? {
            return Ok(secret_saved(Some(reason), None));
        }
        let replaced = matches!(before, Entry::Reference(_)).then_some("reference");
        Ok(secret_saved(None, replaced))
    }

    // `clearModuleSecret`.
    fn clear_module_secret(&self, name: &str, step: Option<String>) -> Handled {
        let known = self.known_step(step.as_deref())?;
        if known.is_none() && step.is_some() {
            return Ok(json!({ "cleared": true }));
        }
        self.modules().clear_secret(name, known.as_deref())?;
        Ok(json!({ "cleared": true }))
    }

    // `revealModuleSecret`.
    fn reveal_module_secret(&self, name: &str, step: Option<String>) -> Handled {
        let known = self.known_step(step.as_deref())?;
        if known.is_none() && step.is_some() {
            return Ok(json!({ "state": "absent" }));
        }
        Ok(match self.modules().read_entry(name, known.as_deref())? {
            Entry::Value(value) => json!({ "state": "value", "value": value }),
            other => json!({ "state": other.state() }),
        })
    }

    // `listEnvironmentVariables`.
    fn list_variables(&self, step: Option<String>) -> Handled {
        let step = self.known_step(step.as_deref())?;
        let modules = self.modules();
        let mut variables: Vec<Value> = modules
            .list_variables(None)
            .into_iter()
            .map(|(name, value)| json!({ "name": name, "value": value, "scope": "shared" }))
            .collect();
        if let Some(step) = step.as_deref() {
            variables.extend(
                modules
                    .list_variables(Some(step))
                    .into_iter()
                    .map(|(name, value)| json!({ "name": name, "value": value, "scope": "step" })),
            );
        }
        Ok(json!({ "variables": variables }))
    }

    // `setEnvironmentVariable`.
    fn set_variable(&self, name: &str, value: &str, step: Option<String>) -> Handled {
        let refused = |problem: String| Ok(json!({ "saved": false, "problem": problem }));
        if let Some(step) = step.as_deref()
            && self.known_step(Some(step))?.is_none()
        {
            return refused(
                "Publish the pipeline first — a variable can only be set on a step that has been saved.".into(),
            );
        }
        if let Some(problem) = reserved_variable_problem(name) {
            return refused(problem);
        }
        if value.is_empty() {
            return refused(format!(
                "Give {name} a value. An empty one would reach a run as if it were not set — remove the variable instead."
            ));
        }
        if value.contains('\0') {
            return refused(format!(
                "{name}'s value contains a NUL character, which no environment variable can hold."
            ));
        }
        let step = self.known_step(step.as_deref())?;
        let modules = self.modules();
        if !matches!(modules.read_entry(name, step.as_deref())?, Entry::Absent) {
            return refused(format!(
                "{name} is already in the {SECRETS_LIST} list{for_step}. A name is a secret or an environment variable, never both — remove it from {SECRETS_LIST} first to make it a variable.",
                for_step = if step.is_none() { "" } else { " for this step" },
            ));
        }
        modules.store_variable(name, value, step.as_deref())?;
        Ok(json!({ "saved": true, "problem": null }))
    }

    // `clearEnvironmentVariable`.
    fn clear_variable(&self, name: &str, step: Option<String>) -> Handled {
        let known = self.known_step(step.as_deref())?;
        if known.is_none() && step.is_some() {
            return Ok(json!({ "cleared": true }));
        }
        if !is_name(name) {
            return Ok(json!({ "cleared": false }));
        }
        self.modules().clear_variable(name, known.as_deref())?;
        Ok(json!({ "cleared": true }))
    }

    /// `getMcpServer(db, id) !== undefined`, the row's JSON columns parsed as drizzle reads them.
    fn server_exists(&self, server: &str) -> Result<bool, Fault> {
        let row: Option<[Sql; 4]> = self
            .store
            .read(|connection| {
                let mut statement = connection.prepare_cached(
                    "SELECT args, headers, env_names, connector FROM mcp_servers WHERE id = ?1",
                )?;
                let mut rows = statement.query_map([server], |row| {
                    Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
                })?;
                rows.next().transpose()
            })
            .map_err(Fault::Internal)?;
        let Some(columns) = row else { return Ok(false) };
        for column in &columns {
            json_column(column).map_err(Fault::Internal)?;
        }
        Ok(true)
    }

    fn servers(&self) -> ServerStore {
        ServerStore {
            directory: self.secrets.user_data.join("mcp-server-secrets"),
            crypt: self.crypt(),
        }
    }

    // `setMcpServerSecretCommand`.
    fn set_server_secret(&self, server: &str, name: &str, value: &str) -> Handled {
        let servers = self.servers();
        let keychain = servers.crypt.status();
        if !self.server_exists(server)? {
            return Ok(
                json!({ "saved": false, "problem": "That MCP server no longer exists.", "keychain": keychain.value() }),
            );
        }
        Ok(match servers.store(server, name, value)? {
            Ok(()) => json!({ "saved": true, "problem": null, "keychain": keychain.value() }),
            Err(reason) => {
                json!({ "saved": false, "problem": reason, "keychain": keychain.value() })
            }
        })
    }

    // `clearMcpServerSecretCommand`.
    fn clear_server_secret(&self, server: &str, name: &str) -> Handled {
        if self.server_exists(server)? {
            self.servers().clear(server, name)?;
        }
        Ok(json!({ "cleared": true }))
    }

    // `revealMcpServerSecretCommand`.
    fn reveal_server_secret(&self, server: &str, name: &str) -> Handled {
        if !self.server_exists(server)? {
            return Ok(json!({ "state": "absent" }));
        }
        Ok(match self.servers().read(server, name)? {
            Entry::Value(value) => json!({ "state": "value", "value": value }),
            other => json!({ "state": other.state() }),
        })
    }

    /// `listOrganisationSecretNames`: the names in `<userData>/organisation-secrets` that decrypt.
    fn organisation_names(&self) -> Result<Vec<String>, Fault> {
        let directory = self.secrets.user_data.join("organisation-secrets");
        let crypt = self.crypt();
        let mut names = Vec::new();
        for entry in read_dir_sorted(&directory) {
            let Some(name) = entry
                .strip_prefix(SECRET_PREFIX)
                .and_then(|rest| rest.strip_suffix(SECRET_SUFFIX))
            else {
                continue;
            };
            // Not filtered first: a file whose name is no name is refused by `fileFor`.
            let path = file_for(&directory, SECRET_PREFIX, name, SECRET_SUFFIX, "secret")?;
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if crypt.decrypt_string(&bytes).is_ok() {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        Ok(names)
    }
}

/// `moduleSecrets:set`'s answer.
fn secret_saved(problem: Option<&str>, replaced: Option<&str>) -> Value {
    json!({ "saved": problem.is_none(), "problem": problem, "replaced": replaced })
}

// ── The payloads, checked as zod checks them ────────────────────────

type Issues = Vec<String>;

/// The message `moduleSecrets:*` and `mcpServers:*` refuse a name with.
const NAME_MESSAGE: &str = "Use an environment-variable name.";
/// `MODULE_ENV_NAME_MESSAGE`, which `EnvironmentVariableNameSchema` refuses a name with.
const VARIABLE_NAME_MESSAGE: &str =
    "Use an environment-variable name: letters, digits and underscores, not starting with a digit.";

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// `z.string()`.
fn string(fields: &Map<String, Value>, key: &str, issues: &mut Issues) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

/// `z.string().regex(NAME_PATTERN, message)`.
fn name(
    fields: &Map<String, Value>,
    key: &str,
    message: &str,
    issues: &mut Issues,
) -> Option<String> {
    let text = string(fields, key, issues)?;
    if is_name(&text) {
        Some(text)
    } else {
        issues.push(message.to_owned());
        None
    }
}

/// `z.string().min(1)`.
fn filled(fields: &Map<String, Value>, key: &str, issues: &mut Issues) -> Option<String> {
    let text = string(fields, key, issues)?;
    if text.is_empty() {
        issues.push("Too small: expected string to have >=1 characters".into());
        None
    } else {
        Some(text)
    }
}

/// `stepId: z.string().nullable().optional()`: `None` for the shared scope.
fn step_id(fields: &Map<String, Value>, issues: &mut Issues) -> Option<Option<String>> {
    match fields.get("stepId") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

fn done<T>(issues: Issues, value: Option<T>) -> Result<T, Issues> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `{ stepId }`.
fn check_scope(payload: Option<&Value>) -> Result<Option<String>, Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let step = step_id(fields, &mut issues);
    done(issues, step)
}

/// `{ name: z.string(), stepId }`.
fn check_clear(payload: Option<&Value>) -> Result<(String, Option<String>), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let name = string(fields, "name", &mut issues);
    let step = step_id(fields, &mut issues);
    done(issues, name.zip(step))
}

/// `moduleSecrets:reveal`: `{ name, stepId }`, the name held to the pattern.
fn check_reveal(payload: Option<&Value>) -> Result<(String, Option<String>), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let name = name(fields, "name", NAME_MESSAGE, &mut issues);
    let step = step_id(fields, &mut issues);
    done(issues, name.zip(step))
}

struct SetSecret {
    name: String,
    value: Option<String>,
    /// The reference's `variable`, itself optional.
    reference: Option<Option<String>>,
    step: Option<String>,
}

/// `moduleSecrets:set`.
fn check_set_secret(payload: Option<&Value>) -> Result<SetSecret, Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let name = name(fields, "name", NAME_MESSAGE, &mut issues);
    let value = match fields.get("value") {
        None => Some(None),
        Some(_) => filled(fields, "value", &mut issues).map(Some),
    };
    let reference = match fields.get("reference") {
        None => Some(None),
        Some(Value::Object(reference)) => match reference.get("variable") {
            None => Some(Some(None)),
            Some(_) => self::name(reference, "variable", NAME_MESSAGE, &mut issues)
                .map(|variable| Some(Some(variable))),
        },
        other => {
            issues.push(super::expected("object", other));
            None
        }
    };
    let step = step_id(fields, &mut issues);
    let checked = match (name, value, reference, step) {
        (Some(name), Some(value), Some(reference), Some(step)) => Some(SetSecret {
            name,
            value,
            reference,
            step,
        }),
        _ => None,
    };
    done(issues, checked)
}

/// `environmentVariables:set`.
fn check_set_variable(payload: Option<&Value>) -> Result<(String, String, Option<String>), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let name = name(fields, "name", VARIABLE_NAME_MESSAGE, &mut issues);
    let value = string(fields, "value", &mut issues);
    let step = step_id(fields, &mut issues);
    done(
        issues,
        name.zip(value)
            .zip(step)
            .map(|((name, value), step)| (name, value, step)),
    )
}

/// `mcpServers:setSecret`.
fn check_server_value(payload: Option<&Value>) -> Result<(String, String, String), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let server = string(fields, "serverId", &mut issues);
    let name = name(fields, "name", NAME_MESSAGE, &mut issues);
    let value = filled(fields, "value", &mut issues);
    done(
        issues,
        server
            .zip(name)
            .zip(value)
            .map(|((server, name), value)| (server, name, value)),
    )
}

/// `mcpServers:clearSecret` and `mcpServers:revealSecret`.
fn check_server_name(payload: Option<&Value>) -> Result<(String, String), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let server = string(fields, "serverId", &mut issues);
    let name = name(fields, "name", NAME_MESSAGE, &mut issues);
    done(issues, server.zip(name))
}

// ── Environment variables' names ────────────────────────────────────

const ENVIRONMENT_VARIABLES_LIST: &str = "Environment variables";
const SECRETS_LIST: &str = "Secrets";

/// `reservedEnvironmentVariableProblem` (`packages/core/src/schemas/environmentVariables.ts`).
fn reserved_variable_problem(name: &str) -> Option<String> {
    let upper = name.to_uppercase();
    if ["PATH", "HOME"].contains(&upper.as_str()) {
        return Some(format!(
            "EO sets {name} itself for every run, so it cannot be an environment variable here."
        ));
    }
    if upper.starts_with("EO_") {
        return Some(format!(
            "Names starting EO_ are EO's own: EO sets them itself for a run, so {name} cannot be an environment variable here."
        ));
    }
    let backend = [
        "ANTHROPIC_API_KEY",
        "CODEX_HOME",
        "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
        "CLAUDE_CODE_FORK_SUBAGENT",
        "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING",
    ];
    backend.contains(&upper.as_str()).then(|| {
        format!(
            "EO sets {name} itself when it starts an agent's backend, so it cannot be an environment variable here."
        )
    })
}

// ── The stores on disk ──────────────────────────────────────────────

const SECRET_PREFIX: &str = "secret-";
const SECRET_SUFFIX: &str = ".bin";
const REFERENCE_PREFIX: &str = "reference-";
const REFERENCE_SUFFIX: &str = ".json";
const VARIABLE_PREFIX: &str = "variable-";
const VARIABLE_SUFFIX: &str = ".json";

/// The properties every object inherits from `Object.prototype`, which `process.env[name]`
/// reads when the environment has no such variable.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// What a name holds in one scope (`ScopeEntry`, `McpSecretRead`).
enum Entry {
    Value(String),
    Absent,
    Unreadable,
    Reference(String),
}

impl Entry {
    fn state(&self) -> &'static str {
        match self {
            Entry::Value(_) => "value",
            Entry::Absent => "absent",
            Entry::Unreadable => "unreadable",
            Entry::Reference(_) => "reference",
        }
    }
}

/// `fileFor` and its siblings: the name checked rather than escaped, or the throw.
fn file_for(
    directory: &Path,
    prefix: &str,
    name: &str,
    suffix: &str,
    what: &str,
) -> Result<PathBuf, Fault> {
    if is_name(name) {
        Ok(directory.join(format!("{prefix}{name}{suffix}")))
    } else {
        Err(Fault::Thrown(format!(
            "Error: refusing to build a {what} path from {}",
            js_json_string(name)
        )))
    }
}

/// `JSON.stringify` of a string.
fn js_json_string(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

/// `readdirSync`'s names, as libuv's `scandir` sorts them (by bytes), or none when it fails.
/// A name that is not UTF-8 is decoded as Node decodes it.
fn read_dir_sorted(directory: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<OsString> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .collect();
    names.sort_unstable_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    names
        .into_iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

/// Whether a failed read means "no such entry" (`isMissing`: `ENOENT`).
fn is_missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

fn io(error: std::io::Error) -> Fault {
    Fault::Internal(error.to_string())
}

/// `writeFileSync(path, bytes, { mode: 0o600 })`.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// `rmSync(path, { force: true })`: a file that is not there is not an error.
fn remove_forced(path: &Path) -> Result<(), Fault> {
    match std::fs::remove_file(path) {
        Err(error) if !is_missing(&error) => Err(io(error)),
        _ => Ok(()),
    }
}

/// One reference, as `listReferences` lists it.
struct Reference {
    name: String,
    variable: String,
    available: bool,
}

impl Reference {
    fn listed(self, scope: &str) -> Value {
        json!({ "name": self.name, "variable": self.variable, "scope": scope, "available": self.available })
    }
}

/// `modules/secrets.ts`, over `<userData>/module-secrets`.
struct ModuleStore<'a> {
    directory: PathBuf,
    crypt: OsCrypt,
    environment: &'a Environment,
}

impl ModuleStore<'_> {
    /// `directoryFor`: a step's scope is the SHA-256 of its id.
    fn directory_for(&self, scope: Option<&str>) -> PathBuf {
        match scope {
            None => self.directory.clone(),
            Some(scope) => self
                .directory
                .join("steps")
                .join(crypto::hex(&crypto::sha256(scope.as_bytes()))),
        }
    }

    /// `fromEnvironment(…) !== null`: the variable is set and not empty.
    fn in_environment(&self, variable: &str) -> bool {
        match (self.environment)(variable) {
            Some(value) => !value.is_empty(),
            None => OBJECT_PROTOTYPE.contains(&variable),
        }
    }

    // `storeSecret`: `Err` the refusal, `Ok` stored.
    fn store_secret(
        &self,
        name: &str,
        value: &str,
        scope: Option<&str>,
    ) -> Result<Result<(), &'static str>, Fault> {
        if !self.crypt.available {
            return Ok(Err(
                "This machine has no OS keychain available, so EO cannot store a module secret safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).",
            ));
        }
        let directory = self.directory_for(scope);
        std::fs::create_dir_all(&directory).map_err(io)?;
        let path = file_for(&directory, SECRET_PREFIX, name, SECRET_SUFFIX, "secret")?;
        let encrypted = self
            .crypt
            .encrypt_string(value)
            .map_err(|message| Fault::Thrown(format!("Error: {message}")))?;
        write_private(&path, &encrypted).map_err(io)?;
        remove_forced(&file_for(
            &directory,
            REFERENCE_PREFIX,
            name,
            REFERENCE_SUFFIX,
            "reference",
        )?)?;
        Ok(Ok(()))
    }

    // `storeReference`.
    fn store_reference(
        &self,
        name: &str,
        variable: &str,
        scope: Option<&str>,
    ) -> Result<(), Fault> {
        if !is_name(variable) {
            return Err(Fault::Thrown(format!(
                "Error: refusing to reference {}, which is not a variable name",
                js_json_string(variable)
            )));
        }
        let directory = self.directory_for(scope);
        let path = file_for(
            &directory,
            REFERENCE_PREFIX,
            name,
            REFERENCE_SUFFIX,
            "reference",
        )?;
        std::fs::create_dir_all(&directory).map_err(io)?;
        remove_forced(&file_for(
            &directory,
            SECRET_PREFIX,
            name,
            SECRET_SUFFIX,
            "secret",
        )?)?;
        write_private(
            &path,
            json!({ "variable": variable }).to_string().as_bytes(),
        )
        .map_err(io)
    }

    // `readSecretEntry`.
    fn read_secret_entry(&self, name: &str, scope: Option<&str>) -> Result<Entry, Fault> {
        let path = file_for(
            &self.directory_for(scope),
            SECRET_PREFIX,
            name,
            SECRET_SUFFIX,
            "secret",
        )?;
        Ok(match std::fs::read(&path) {
            Err(error) if is_missing(&error) => Entry::Absent,
            Err(_) => Entry::Unreadable,
            Ok(bytes) => match self.crypt.decrypt_string(&bytes) {
                Ok(value) => Entry::Value(value),
                Err(_) => Entry::Unreadable,
            },
        })
    }

    // `clearSecret`.
    fn clear_secret(&self, name: &str, scope: Option<&str>) -> Result<(), Fault> {
        let directory = self.directory_for(scope);
        remove_forced(&file_for(
            &directory,
            SECRET_PREFIX,
            name,
            SECRET_SUFFIX,
            "secret",
        )?)?;
        remove_forced(&file_for(
            &directory,
            REFERENCE_PREFIX,
            name,
            REFERENCE_SUFFIX,
            "reference",
        )?)
    }

    // `readEntry`: a stored value first, then a reference.
    fn read_entry(&self, name: &str, scope: Option<&str>) -> Result<Entry, Fault> {
        let stored = self.read_secret_entry(name, scope)?;
        if !matches!(stored, Entry::Absent) {
            return Ok(stored);
        }
        let path = file_for(
            &self.directory_for(scope),
            REFERENCE_PREFIX,
            name,
            REFERENCE_SUFFIX,
            "reference",
        )?;
        Ok(match std::fs::read(&path) {
            Err(error) if is_missing(&error) => Entry::Absent,
            Err(_) => Entry::Unreadable,
            Ok(bytes) => match json_field(&bytes, "variable") {
                Some(Value::String(variable)) if is_name(&variable) => Entry::Reference(variable),
                _ => Entry::Unreadable,
            },
        })
    }

    /// `resolveEntry(…).state === "value"`.
    fn resolves(&self, name: &str, scope: Option<&str>) -> Result<bool, Fault> {
        Ok(match self.read_entry(name, scope)? {
            Entry::Value(_) => true,
            Entry::Reference(variable) => self.in_environment(&variable),
            Entry::Absent | Entry::Unreadable => false,
        })
    }

    // `storeVariable`: written beside and renamed over.
    fn store_variable(&self, name: &str, value: &str, scope: Option<&str>) -> Result<(), Fault> {
        let directory = self.directory_for(scope);
        let path = file_for(
            &directory,
            VARIABLE_PREFIX,
            name,
            VARIABLE_SUFFIX,
            "variable",
        )?;
        std::fs::create_dir_all(&directory).map_err(io)?;
        let mut pending = path.clone().into_os_string();
        pending.push(format!(".{}.tmp", std::process::id()));
        let pending = PathBuf::from(pending);
        write_private(&pending, json!({ "value": value }).to_string().as_bytes()).map_err(io)?;
        std::fs::rename(&pending, &path).map_err(io)
    }

    // `readVariableEntry`.
    fn read_variable_entry(&self, name: &str, scope: Option<&str>) -> Result<Entry, Fault> {
        let path = file_for(
            &self.directory_for(scope),
            VARIABLE_PREFIX,
            name,
            VARIABLE_SUFFIX,
            "variable",
        )?;
        Ok(match std::fs::read(&path) {
            Err(error) if is_missing(&error) => Entry::Absent,
            Err(_) => Entry::Unreadable,
            Ok(bytes) => match json_field(&bytes, "value") {
                Some(Value::String(value)) if !value.is_empty() => Entry::Value(value),
                _ => Entry::Unreadable,
            },
        })
    }

    // `clearVariable`.
    fn clear_variable(&self, name: &str, scope: Option<&str>) -> Result<(), Fault> {
        remove_forced(&file_for(
            &self.directory_for(scope),
            VARIABLE_PREFIX,
            name,
            VARIABLE_SUFFIX,
            "variable",
        )?)
    }

    // `hasVariable`.
    fn has_variable(&self, name: &str, scope: Option<&str>) -> Result<bool, Fault> {
        Ok(!matches!(
            self.read_variable_entry(name, scope)?,
            Entry::Absent
        ))
    }

    /// The names a scope's directory holds under one prefix and suffix, held to the pattern.
    fn names(&self, scope: Option<&str>, kinds: &[(&str, &str)]) -> Vec<String> {
        let mut names: Vec<String> = read_dir_sorted(&self.directory_for(scope))
            .into_iter()
            .filter_map(|entry| {
                kinds.iter().find_map(|(prefix, suffix)| {
                    entry
                        .strip_prefix(prefix)
                        .and_then(|rest| rest.strip_suffix(suffix))
                        .map(str::to_owned)
                })
            })
            .filter(|name| is_name(name))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// `entryNames`: a stored value's or a reference's.
    fn entry_names(&self, scope: Option<&str>) -> Vec<String> {
        self.names(
            scope,
            &[
                (SECRET_PREFIX, SECRET_SUFFIX),
                (REFERENCE_PREFIX, REFERENCE_SUFFIX),
            ],
        )
    }

    // `listVariables`: the readable ones, with their values.
    fn list_variables(&self, scope: Option<&str>) -> Vec<(String, String)> {
        self.names(scope, &[(VARIABLE_PREFIX, VARIABLE_SUFFIX)])
            .into_iter()
            .filter_map(|name| match self.read_variable_entry(&name, scope) {
                Ok(Entry::Value(value)) => Some((name, value)),
                _ => None,
            })
            .collect()
    }

    // `listStoredNames`.
    fn list_stored_names(&self, scope: Option<&str>) -> Vec<String> {
        self.entry_names(scope)
            .into_iter()
            .filter(|name| {
                matches!(
                    self.read_entry(name, scope),
                    Ok(Entry::Value(_) | Entry::Unreadable)
                )
            })
            .collect()
    }

    // `listReferences`.
    fn list_references(&self, scope: Option<&str>) -> Vec<Reference> {
        self.entry_names(scope)
            .into_iter()
            .filter_map(|name| match self.read_entry(&name, scope) {
                Ok(Entry::Reference(variable)) => Some(Reference {
                    available: self.in_environment(&variable),
                    name,
                    variable,
                }),
                _ => None,
            })
            .collect()
    }

    // `listSecretNames`.
    fn list_secret_names(&self, scope: Option<&str>) -> Vec<String> {
        self.entry_names(scope)
            .into_iter()
            .filter(|name| self.resolves(name, scope).unwrap_or(false))
            .collect()
    }
}

/// `JSON.parse(text)` of a file read as UTF-8, and one field of it when it is an object.
fn json_field(bytes: &[u8], field: &str) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes);
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(mut fields) => fields.remove(field),
        _ => None,
    }
}

/// What `mcpKeychainStatus` says of the keychain.
struct KeychainStatus {
    available: bool,
    backend: String,
    weak: bool,
    warning: Option<&'static str>,
}

impl KeychainStatus {
    fn value(&self) -> Value {
        json!({ "available": self.available, "backend": self.backend, "weak": self.weak, "warning": self.warning })
    }
}

/// `mcp/serverSecrets.ts`, over `<userData>/mcp-server-secrets`.
struct ServerStore {
    directory: PathBuf,
    crypt: OsCrypt,
}

impl ServerStore {
    /// `directoryFor`: the id checked, since EO minted it.
    fn directory_for(&self, server: &str) -> Result<PathBuf, Fault> {
        if !server.is_empty()
            && server
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            Ok(self.directory.join(server))
        } else {
            Err(Fault::Thrown(format!(
                "Error: refusing to build a secret path from {}",
                js_json_string(server)
            )))
        }
    }

    fn file_for(&self, server: &str, name: &str) -> Result<PathBuf, Fault> {
        file_for(
            &self.directory_for(server)?,
            SECRET_PREFIX,
            name,
            SECRET_SUFFIX,
            "secret",
        )
    }

    // `storeMcpServerSecret`: a failure of the keychain or the disk is a sentence.
    fn store(
        &self,
        server: &str,
        name: &str,
        value: &str,
    ) -> Result<Result<(), &'static str>, Fault> {
        let keychain = self.crypt.status();
        if !keychain.available || keychain.weak {
            return Ok(Err(keychain
                .warning
                .unwrap_or("This machine has no keychain EO can use.")));
        }
        let directory = self.directory_for(server)?;
        let path = file_for(&directory, SECRET_PREFIX, name, SECRET_SUFFIX, "secret")?;
        let Ok(encrypted) = self.crypt.encrypt_string(value) else {
            return Ok(Err(
                "This machine's keychain refused to encrypt that value, so nothing was stored. That usually means the keyring has locked or gone away since EO started — unlock it, or restart EO, and set the value again.",
            ));
        };
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700);
        }
        if builder
            .create(&directory)
            .and_then(|()| write_private(&path, &encrypted))
            .is_err()
        {
            return Ok(Err(
                "EO encrypted that value but could not write it to its own storage on this machine, so nothing was stored. Check that EO's data directory is writable and has space, and set the value again.",
            ));
        }
        Ok(Ok(()))
    }

    // `readMcpServerSecretEntry`: any failed read is absent.
    fn read(&self, server: &str, name: &str) -> Result<Entry, Fault> {
        let path = self.file_for(server, name)?;
        Ok(match std::fs::read(&path) {
            Err(_) => Entry::Absent,
            Ok(bytes) => match self.crypt.decrypt_string(&bytes) {
                Ok(value) => Entry::Value(value),
                Err(_) => Entry::Unreadable,
            },
        })
    }

    // `clearMcpServerSecret`.
    fn clear(&self, server: &str, name: &str) -> Result<(), Fault> {
        remove_forced(&self.file_for(server, name)?)
    }
}

/// A JSON column as drizzle reads it: `JSON.parse` of the text, or the throw.
fn json_column(value: &Sql) -> Result<Value, String> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => super::js::number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text).map_err(|error| format!("JSON.parse: {error}"))
}

// ── os_crypt ────────────────────────────────────────────────────────

// Electron's words (`osCrypt.ts`).
const ENCRYPT_UNAVAILABLE: &str = "Error while encrypting the text provided to safeStorage.encryptString. Encryption is not available.";
const ENCRYPT_FAILED: &str =
    "Error while encrypting the text provided to safeStorage.encryptString.";
const DECRYPT_UNAVAILABLE: &str = "Error while decrypting the ciphertext provided to safeStorage.decryptString. Decryption is not available.";
const DECRYPT_FAILED: &str =
    "Error while decrypting the ciphertext provided to safeStorage.decryptString.";

const GCM_NONCE_BYTES: usize = 12;
const GCM_TAG_BYTES: usize = 16;

/// Which of os_crypt's formats the keys are for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Linux,
    Darwin,
    Win32,
}

/// Electron's `safeStorage` without Electron (`secrets/osCrypt.ts`, `createOsCryptStore`):
/// the keys `hello` carries, and Chromium's arithmetic.
pub struct OsCrypt {
    scheme: Scheme,
    v10: Option<Vec<u8>>,
    v11: Option<Vec<u8>>,
    backend: String,
    available: bool,
}

impl OsCrypt {
    /// The store `platform/shell.ts` builds from `hello.keychain`.
    pub fn from_keychain(keychain: &Keychain) -> Self {
        let key = |text: &Option<String>| {
            text.as_deref().map(|text| {
                base64::engine::general_purpose::STANDARD
                    .decode(text)
                    .unwrap_or_default()
            })
        };
        Self {
            scheme: match keychain.scheme {
                "darwin" => Scheme::Darwin,
                "win32" => Scheme::Win32,
                _ => Scheme::Linux,
            },
            v10: key(&keychain.v10),
            v11: key(&keychain.v11),
            backend: keychain.backend.clone(),
            available: keychain.available,
        }
    }

    /// `isEncryptionAvailable()`.
    pub fn is_available(&self) -> bool {
        self.available
    }

    /// `encryptString`: the ciphertext, or Electron's error.
    pub fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, &'static str> {
        if !self.available {
            return Err(ENCRYPT_UNAVAILABLE);
        }
        // Chromium's os_crypt writes nothing for nothing.
        if plain.is_empty() {
            return Ok(Vec::new());
        }
        self.encrypt(plain.as_bytes()).ok_or(ENCRYPT_FAILED)
    }

    /// `decryptString`: the text, or Electron's error.
    pub fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, &'static str> {
        if !self.available {
            return Err(DECRYPT_UNAVAILABLE);
        }
        if encrypted.is_empty() {
            return Ok(String::new());
        }
        self.decrypt(encrypted)
            .map(|plain| String::from_utf8_lossy(&plain).into_owned())
            .ok_or(DECRYPT_FAILED)
    }

    fn encrypt(&self, plain: &[u8]) -> Option<Vec<u8>> {
        if self.scheme == Scheme::Win32 {
            let key = self.v10.as_deref()?;
            let nonce = crypto::random_nonce()?;
            let (body, tag) = crypto::gcm_encrypt(key, &nonce, plain)?;
            return Some([b"v10".as_slice(), &nonce, &body, &tag].concat());
        }
        // Chromium writes v11 whenever the desktop keeps a password for it.
        if self.scheme == Scheme::Linux
            && let Some(key) = self.v11.as_deref()
        {
            return Some([b"v11".as_slice(), &crypto::cbc_encrypt(key, plain)?].concat());
        }
        let key = self.v10.as_deref()?;
        Some([b"v10".as_slice(), &crypto::cbc_encrypt(key, plain)?].concat())
    }

    fn decrypt(&self, data: &[u8]) -> Option<Vec<u8>> {
        let (prefix, body) = data.split_at(data.len().min(3));
        if self.scheme == Scheme::Win32 {
            let key = self.v10.as_deref().filter(|_| prefix == b"v10")?;
            if body.len() < GCM_NONCE_BYTES + GCM_TAG_BYTES {
                return None;
            }
            let (nonce, rest) = body.split_at(GCM_NONCE_BYTES);
            let (cipher, tag) = rest.split_at(rest.len() - GCM_TAG_BYTES);
            return crypto::gcm_decrypt(key, nonce, cipher, tag);
        }
        if prefix == b"v11" && self.scheme == Scheme::Linux {
            return crypto::cbc_decrypt(self.v11.as_deref()?, body);
        }
        if prefix == b"v10" {
            return crypto::cbc_decrypt(self.v10.as_deref()?, body);
        }
        // Chromium's linux os_crypt hands back data with no version prefix as it is.
        (self.scheme == Scheme::Linux).then(|| data.to_vec())
    }

    /// `mcpKeychainStatus`.
    fn status(&self) -> KeychainStatus {
        if !self.available {
            return KeychainStatus {
                available: false,
                backend: self.backend.clone(),
                weak: false,
                warning: Some(
                    "This machine has no OS keychain available, so EO cannot hold an MCP server's secrets safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).",
                ),
            };
        }
        if self.backend == "basic_text" {
            return KeychainStatus {
                available: true,
                backend: self.backend.clone(),
                weak: true,
                warning: Some(
                    "This machine's keychain is unlocked storage in disguise: Electron fell back to its `basic_text` backend, which uses a fixed password, so anything running as you could read an MCP server's token. Start a keyring (gnome-keyring or kwallet) and set the value again.",
                ),
            };
        }
        KeychainStatus {
            available: true,
            backend: self.backend.clone(),
            weak: false,
            warning: None,
        }
    }
}

/// AES in the two modes os_crypt uses, and SHA-256, through the RustCrypto crates, as Node's
/// `crypto` (OpenSSL) computes them.
mod crypto {
    use aes_gcm::aead::{AeadInPlace, KeyInit};
    use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
    use sha2::Digest;

    /// os_crypt's IV: sixteen spaces.
    const CBC_IV: [u8; 16] = [b' '; 16];

    /// AES-128-CBC with PKCS#7. `None` for a key that is not 128 bits.
    pub fn cbc_encrypt(key: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
        let encryptor = cbc::Encryptor::<aes::Aes128>::new_from_slices(key, &CBC_IV).ok()?;
        Some(encryptor.encrypt_padded_vec_mut::<Pkcs7>(plain))
    }

    /// AES-128-CBC with PKCS#7: a padding byte of 1 to 16 that every padding byte repeats, as
    /// OpenSSL checks it. `None` for any failure, an empty or ragged body among them.
    pub fn cbc_decrypt(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        if data.is_empty() || !data.len().is_multiple_of(16) {
            return None;
        }
        let decryptor = cbc::Decryptor::<aes::Aes128>::new_from_slices(key, &CBC_IV).ok()?;
        decryptor.decrypt_padded_vec_mut::<Pkcs7>(data).ok()
    }

    /// AES-256-GCM with a 96-bit nonce and no additional data: the ciphertext and its tag.
    /// `None` for a key that is not 256 bits.
    pub fn gcm_encrypt(key: &[u8], nonce: &[u8], plain: &[u8]) -> Option<(Vec<u8>, [u8; 16])> {
        if nonce.len() != 12 {
            return None;
        }
        let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
        let mut body = plain.to_vec();
        let tag = cipher
            .encrypt_in_place_detached(aes_gcm::Nonce::from_slice(nonce), b"", &mut body)
            .ok()?;
        let mut out = [0u8; 16];
        out.copy_from_slice(&tag);
        Some((body, out))
    }

    /// AES-256-GCM: the plaintext when the tag is the ciphertext's, else `None`.
    pub fn gcm_decrypt(key: &[u8], nonce: &[u8], cipher: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
        if nonce.len() != 12 || tag.len() != 16 {
            return None;
        }
        let aead = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
        let mut plain = cipher.to_vec();
        aead.decrypt_in_place_detached(
            aes_gcm::Nonce::from_slice(nonce),
            b"",
            &mut plain,
            aes_gcm::Tag::from_slice(tag),
        )
        .ok()?;
        Some(plain)
    }

    /// `randomBytes(12)`.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub fn random_nonce() -> Option<[u8; 12]> {
        Some(rand::random())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub fn random_nonce() -> Option<[u8; 12]> {
        None
    }

    /// `createHash("sha256").update(bytes).digest()`.
    pub fn sha256(bytes: &[u8]) -> [u8; 32] {
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&sha2::Sha256::digest(bytes));
        digest
    }

    pub fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

// ── What an agent run on a step is given (EO-487, EO-584) ───────────────────────────────────

/// `directoryFor(options, scope)` over `<userData>/module-secrets`: a step's scope is the SHA-256
/// of its id.
fn scoped_directory(root: &Path, scope: Option<&str>) -> PathBuf {
    match scope {
        None => root.to_path_buf(),
        Some(scope) => root
            .join("steps")
            .join(crypto::hex(&crypto::sha256(scope.as_bytes()))),
    }
}

/// `variableNames(options, scope)`: the names with a variable file in one scope, sorted.
fn variable_names(root: &Path, scope: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = read_dir_sorted(&scoped_directory(root, scope))
        .into_iter()
        .filter_map(|entry| {
            entry
                .strip_prefix(VARIABLE_PREFIX)
                .and_then(|rest| rest.strip_suffix(VARIABLE_SUFFIX))
                .map(str::to_owned)
        })
        .filter(|name| is_name(name))
        .collect();
    names.sort_unstable();
    names
}

/// `readVariableEntry(options, name, scope)`'s value, where it has one.
fn variable_value(root: &Path, name: &str, scope: Option<&str>) -> Option<String> {
    let path =
        scoped_directory(root, scope).join(format!("{VARIABLE_PREFIX}{name}{VARIABLE_SUFFIX}"));
    match json_field(&std::fs::read(path).ok()?, "value") {
        Some(Value::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    }
}

/// `listVariables(options, scope)`: the readable ones, with their values.
fn listed_variables(root: &Path, scope: Option<&str>) -> Vec<(String, String)> {
    variable_names(root, scope)
        .into_iter()
        .filter_map(|name| variable_value(root, &name, scope).map(|value| (name, value)))
        .collect()
}

/// `agentRunVariables(options, stepId, trialScope?)`: every shared variable, with the step's own
/// over them name by name; on a redirected trial step, the step's own names withheld and its
/// trial-only ones laid over what is left. `root` is `<userData>/module-secrets`.
pub fn agent_run_variables(
    root: &Path,
    step_id: Option<&str>,
    trial_scope: Option<&str>,
) -> Map<String, Value> {
    let mut variables = Map::new();
    for (name, value) in listed_variables(root, None) {
        variables.insert(name, Value::String(value));
    }
    if let (Some(_), Some(step)) = (trial_scope, step_id) {
        for name in variable_names(root, Some(step)) {
            variables.shift_remove(&name);
        }
    }
    if let Some(scope) = trial_scope.or(step_id) {
        for name in variable_names(root, Some(scope)) {
            match variable_value(root, &name, Some(scope)) {
                Some(value) => {
                    variables.insert(name, Value::String(value));
                }
                None => {
                    variables.shift_remove(&name);
                }
            }
        }
    }
    variables
}

/// `redirectWithheldVariables(options, stepId, trialScope)`: the names the step's own scope sets
/// that its trial-only scope gives no value for.
pub fn redirect_withheld_variables(root: &Path, step_id: &str, trial_scope: &str) -> Vec<String> {
    let redirected: Vec<String> = listed_variables(root, Some(trial_scope))
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    variable_names(root, Some(step_id))
        .into_iter()
        .filter(|name| !redirected.contains(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(text: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .expect("base64")
    }

    fn keychain(scheme: &'static str, v10: Option<Vec<u8>>, v11: Option<Vec<u8>>) -> OsCrypt {
        let encode = |key: Vec<u8>| base64::engine::general_purpose::STANDARD.encode(key);
        OsCrypt::from_keychain(&Keychain {
            scheme,
            v10: v10.map(encode),
            v11: v11.map(encode),
            backend: "test".into(),
            available: true,
        })
    }

    fn win32() -> OsCrypt {
        keychain("win32", Some((0..32u8).map(|n| n * 7 + 1).collect()), None)
    }

    #[test]
    fn sha256_is_nodes() {
        assert_eq!(
            crypto::hex(&crypto::sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let long = format!("{}ü", "x".repeat(200));
        assert_eq!(
            crypto::hex(&crypto::sha256(long.as_bytes())),
            "e6e6e179eab7ed073e7b532fc00c43a7ff65c4552d960bf94960c65ff5b10aec"
        );
        assert_eq!(
            crypto::hex(&crypto::sha256(b"01900000-0000-7000-8000-000000000051")),
            "afff14fd2de43b782ffc1b3789055a426cdd5e9fb4658945dcbe790573bf3e73"
        );
    }

    // `keychain::kdf` is the Linux and macOS derivations; Windows' key is DPAPI's (the shell's).
    #[cfg(not(windows))]
    #[test]
    fn electrons_basic_text_vectors_decrypt() {
        let record: Value = serde_json::from_str(include_str!(
            "../../../../apps/shell/tests/fixtures/electron-safe-storage-basic.json"
        ))
        .expect("JSON");
        let crypt = keychain(
            "linux",
            Some(crate::keychain::kdf::linux_v10().to_vec()),
            None,
        );
        for vector in record["vectors"].as_array().expect("vectors") {
            let cipher = decoded(vector["cipher"].as_str().expect("cipher"));
            let plain = vector["plain"].as_str().expect("plain");
            assert_eq!(crypt.decrypt_string(&cipher).expect("decrypts"), plain);
            // CBC with a fixed IV: what Electron wrote is what this writes.
            assert_eq!(crypt.encrypt_string(plain).expect("encrypts"), cipher);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn cbc_is_nodes_at_a_block_boundary() {
        let crypt = keychain(
            "linux",
            Some(crate::keychain::kdf::linux_v10().to_vec()),
            None,
        );
        let body = crypt.encrypt_string("exactly sixteen!").expect("encrypts");
        assert_eq!(
            &body[3..],
            decoded("jWpMzDKh+fnUeyQNW0v6FbbNZeHIeJ85oWBFgH4tdQA=").as_slice()
        );
    }

    #[test]
    fn gcm_is_nodes() {
        let crypt = win32();
        for (plain, cipher) in [
            (
                "windows ✓",
                "djEwAAECAwQFBgcICQoLybTDF8Yvp86wCQuXbMy3FA/+jmbD4HIjHIqn",
            ),
            ("", "djEw/+7dzLuqmYh3ZlVEKy4/hVwTgk4aOLNFShjUzQ=="),
            (
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "djEwCgoKCgoKCgoKCgoKb4JlIYUpNXmpeFfmEdpMaRKdse2fWFxGpwVwuJV5ZHE1wqVdfvP7BO/TsyrpjuNHqtmgB3HYhNPQKkDWt9zBAfY3",
            ),
        ] {
            let bytes = decoded(cipher);
            assert_eq!(crypt.decrypt_string(&bytes).expect("decrypts"), plain);
            let (body, tag) = crypto::gcm_encrypt(
                &crypt.v10.clone().unwrap_or_default(),
                &bytes[3..15],
                plain.as_bytes(),
            )
            .expect("encrypts");
            assert_eq!([&bytes[..15], &body, &tag].concat(), bytes);
            let mut tampered = bytes.clone();
            if let Some(last) = tampered.last_mut() {
                *last ^= 1;
            }
            assert_eq!(crypt.decrypt_string(&tampered), Err(DECRYPT_FAILED));
        }
        let fresh = crypt.encrypt_string("again").expect("encrypts");
        assert_ne!(fresh, crypt.encrypt_string("again").expect("encrypts"));
        assert_eq!(crypt.decrypt_string(&fresh).expect("decrypts"), "again");
    }

    #[test]
    fn electrons_words_for_what_it_cannot_do() {
        let mut crypt = keychain("linux", None, None);
        assert_eq!(crypt.encrypt_string("x"), Err(ENCRYPT_FAILED));
        assert_eq!(crypt.decrypt_string(b"v10abc"), Err(DECRYPT_FAILED));
        assert_eq!(crypt.decrypt_string(b"plain").as_deref(), Ok("plain"));
        crypt.available = false;
        assert_eq!(crypt.encrypt_string(""), Err(ENCRYPT_UNAVAILABLE));
        assert_eq!(crypt.decrypt_string(b""), Err(DECRYPT_UNAVAILABLE));
        let darwin = keychain("darwin", Some(vec![1; 16]), None);
        assert_eq!(darwin.decrypt_string(b"plain"), Err(DECRYPT_FAILED));
    }
}
