//! What a watch job's check runs its module with: the module host (`modules/runModule.ts`,
//! `node moduleHost.mjs`), behind the seam the TypeScript draws in the same place (`WatchCheck`,
//! `jobs/watch.ts`), so the whole watch intake is testable with a scripted host.
//!
//! [`ModuleHost`] is the real check, `createWatchCheck`: the module run with no item, in a
//! temporary directory removed afterwards, with the shared values of the module's variables and
//! secrets, under the module time limit, everything it needs checked first (EO-816). The run
//! itself is [`super::run_module`], the TypeScript launcher's protocol over the descriptors
//! `eo-process` opens ([`eo_process::spawn_with_pipes`]).
//!
//! On Windows `eo-process` cannot yet open descriptors past stderr in a child, so a check there
//! fails, saying so, and `jobs` is not Rust's by default on Windows (`owns.rs`).
//!
//! [`NoModuleHost`] is what the shell installs under that name (`shell.rs`): with no command it
//! refuses every check as `configuredWatchCheck` refuses one with no host configured; given the
//! command, it is [`ModuleHost`], finding the keychain itself the first time a module declares
//! a secret, since the shell's install hands it no keychain.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use serde_json::Value;

use super::context;
use super::readiness::{self, SecretFiles};
use super::rows::{Job, Module};
use super::run_module::{self, Launcher, RunRequest};
use crate::core::clock::Clock;
use crate::core::timers::Timers;
use crate::link::Keychain;
use crate::ported::secrets::OsCrypt;
use crate::ported::store::Store;

/// One finding, as `WatchFindingSchema` parsed it.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub key: String,
    pub title: String,
    pub body: Option<String>,
    pub spec: Option<Value>,
    pub existing_branch: Option<String>,
    pub repository: Option<String>,
}

impl Finding {
    /// A finding from the host's JSON (already checked by `WatchFindingSchema` there).
    pub fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            key: text("key")?,
            title: text("title")?,
            body: text("body"),
            spec: value.get("spec").filter(|spec| spec.is_object()).cloned(),
            existing_branch: text("existingBranch"),
            repository: text("repository"),
        })
    }
}

/// `ModuleOutcome`.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleOutcome {
    /// `{ ok: true, result, detail, news?, findings?, reason? }`.
    Answered {
        result: String,
        detail: String,
        findings: Option<Vec<Finding>>,
        news: Option<Value>,
        /// An entry check's `refuse` reason.
        reason: Option<String>,
    },
    /// `{ ok: false, reason, options?, timedOut? }`.
    Failed {
        reason: String,
        options: Option<Vec<String>>,
        timed_out: bool,
    },
}

impl ModuleOutcome {
    /// `{ ok: false, reason }`.
    pub fn failed(reason: &str) -> Self {
        Self::Failed {
            reason: reason.to_owned(),
            options: None,
            timed_out: false,
        }
    }

    /// `{ ok: true, result, detail, findings }`.
    pub fn answered(result: &str, detail: &str, findings: Option<Vec<Finding>>) -> Self {
        Self::Answered {
            result: result.to_owned(),
            detail: detail.to_owned(),
            findings,
            news: None,
            reason: None,
        }
    }
}

/// One check that ran: what it answered, and the tail of what the module printed.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRun {
    pub outcome: ModuleOutcome,
    pub output: String,
}

/// What a check resolves with; an error is a check that threw (`The check crashed: …`).
pub type CheckFuture = Pin<Box<dyn Future<Output = Result<CheckRun, String>>>>;

/// What the jobs subsystem hands a check: the store it reads, its clock and its timers.
#[derive(Clone)]
pub struct CheckEnv {
    pub store: Arc<Store>,
    /// The data directory, where the module secrets are.
    pub user_data: Option<PathBuf>,
    pub clock: Arc<dyn Clock>,
    pub timers: Arc<dyn Timers>,
}

/// `WatchCheck`: runs one intake check of this job's module.
pub trait WatchCheck {
    fn check(&self, env: &CheckEnv, job: &Job, module: &Module, trigger: &Value) -> CheckFuture;

    /// The module host entry checks run on, where there is one (`configureEntryChecks`).
    fn host(&self) -> Option<ModuleHost> {
        None
    }

    /// The same, for a check that needs the subsystem's environment to know.
    fn host_for(&self, env: &CheckEnv) -> Option<ModuleHost> {
        let _ = env;
        self.host()
    }
}

/// Which Node runs which host: the backend's Node (`EO_SHELL_NODE`, else `node`; the bundled one
/// once it ships, rust/CORE.md §6 decision 2) and `moduleHost.mjs` where the backend's own
/// resources find it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleHostCommand {
    pub node: std::ffi::OsString,
    pub host_path: PathBuf,
}

impl ModuleHostCommand {
    /// For a development backend at `entry` (`out/shell/index.js`): `resolveResourcePaths`'
    /// `src/main/modules/moduleHost.mjs`.
    pub fn beside_backend(node: std::ffi::OsString, entry: &Path) -> Self {
        let out = entry
            .parent()
            .and_then(Path::parent)
            .unwrap_or_else(|| Path::new("."));
        Self {
            node,
            host_path: out
                .join("..")
                .join("src")
                .join("main")
                .join("modules")
                .join("moduleHost.mjs"),
        }
    }
}

/// Where the keychain the secrets decrypt with comes from.
#[derive(Clone)]
pub enum KeychainSource {
    /// The one the shell found and sent the backend in `hello`.
    Known(Keychain),
    /// Found here, the first time it is needed, as the shell finds it (`keychain::find`).
    FindOnFirstUse,
}

/// The keychain [`KeychainSource::FindOnFirstUse`] found: one per process, as the shell's is.
static FOUND: OnceLock<Keychain> = OnceLock::new();

/// The module host, as this core runs it: `ModuleHostLauncher` and the secrets its runs read.
/// Cheap to clone; every clone is the same host.
#[derive(Clone)]
pub struct ModuleHost(Arc<Host>);

struct Host {
    command: ModuleHostCommand,
    user_data: PathBuf,
    keychain: KeychainSource,
}

impl ModuleHost {
    pub fn new(command: ModuleHostCommand, user_data: PathBuf, keychain: KeychainSource) -> Self {
        Self(Arc::new(Host {
            command,
            user_data,
            keychain,
        }))
    }

    pub fn command(&self) -> &ModuleHostCommand {
        &self.0.command
    }

    /// The secrets, read with the keychain (found now if it has to be).
    pub fn secret_files(&self) -> SecretFiles {
        let keychain = match &self.0.keychain {
            KeychainSource::Known(keychain) => keychain.clone(),
            KeychainSource::FindOnFirstUse => FOUND
                .get_or_init(|| {
                    let user_data = self.0.user_data.clone();
                    // Off the core's thread: the lookup blocks on a runtime of its own.
                    std::thread::spawn(move || crate::keychain::find(&user_data))
                        .join()
                        .unwrap_or_else(|_| Keychain {
                            scheme: "linux",
                            v10: None,
                            v11: None,
                            backend: "unknown".into(),
                            available: false,
                        })
                })
                .clone(),
        };
        SecretFiles {
            user_data: self.0.user_data.clone(),
            crypt: OsCrypt::from_keychain(&keychain),
        }
    }

    /// `ModuleHostLauncher`: `ELECTRON_RUN_AS_NODE=1` as the backend's own launcher sets it, and
    /// the store's reads on fd 6 (`moduleItemReader`).
    pub fn launcher(&self, store: &Arc<Store>) -> Launcher {
        Launcher {
            node: self.0.command.node.clone(),
            host_path: self.0.command.host_path.clone(),
            host_env: vec![("ELECTRON_RUN_AS_NODE".to_owned(), "1".to_owned())],
            items: Some(Rc::new(super::reads::StoreReads::new(Arc::clone(store)))),
        }
    }

    /// The secrets a manifest's `needs.env` reads, or none where it declares none.
    pub fn files_for(&self, manifest: &Value) -> Option<SecretFiles> {
        manifest["needs"]["env"]
            .as_array()
            .is_some_and(|names| !names.is_empty())
            .then(|| self.secret_files())
    }
}

/// `os.tmpdir()`: `TMPDIR`, `TMP` or `TEMP` with a trailing separator dropped, else `/tmp`.
pub fn node_tmpdir() -> PathBuf {
    if eo_process::Platform::current() == eo_process::Platform::Win32 {
        return std::env::temp_dir();
    }
    for name in ["TMPDIR", "TMP", "TEMP"] {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            let text = value.to_string_lossy().into_owned();
            let trimmed = if text.len() > 1 {
                text.trim_end_matches('/')
            } else {
                &text
            };
            return PathBuf::from(if trimmed.is_empty() { "/" } else { trimmed });
        }
    }
    PathBuf::from("/tmp")
}

/// `mkdtempSync(join(tmpdir(), prefix))`: the prefix and six characters of libuv's alphabet.
pub fn make_temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let parent = node_tmpdir();
    for _ in 0..100 {
        let mut random = [0_u8; 6];
        eo_process::sys::random_bytes(&mut random)?;
        let suffix: String = random
            .iter()
            .map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]))
            .collect();
        let path = parent.join(format!("{prefix}{suffix}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::other(
        "no temporary directory could be made",
    ))
}

/// `createWatchCheck(db, options)`, for one check.
async fn watch_check(
    host: ModuleHost,
    env: CheckEnv,
    job: Job,
    module: Module,
    trigger: Value,
) -> Result<CheckRun, String> {
    let cwd = make_temp_dir("eo-watch-").map_err(|error| error.to_string())?;
    let result = async {
        let files = host.files_for(&module.manifest);
        let resolved = readiness::resolve_module_run(&module.manifest, files.as_ref(), &cwd)?;
        if let Some(refusal) = readiness::readiness_refusal(&module.name, &resolved.readiness) {
            return Ok(CheckRun {
                outcome: ModuleOutcome::failed(&refusal),
                output: String::new(),
            });
        }
        let every = trigger["everyMinutes"].as_f64().unwrap_or_default();
        #[allow(clippy::cast_precision_loss)]
        let now = env.clock.now_ms() as f64;
        let context = env.store.read(|connection| {
            context::intake_run_context(connection, &job, every * 60_000.0, now)
        })?;
        let launcher = host.launcher(&env.store);
        let request = RunRequest {
            module: &module,
            item_key: None,
            intake: Some((job.id.clone(), job.name.clone())),
            project_id: context["project"]["id"].as_str().map(str::to_owned),
            cwd: cwd.clone(),
            inputs: trigger["inputs"].clone(),
            env: resolved.env,
            variables: resolved.variables,
            timeout_ms: None,
            context,
            entry: Value::Null,
            entering: Value::Null,
        };
        let mut output = String::new();
        let outcome =
            run_module::run_module(&launcher, &request, Arc::clone(&env.timers), &mut |text| {
                output.push_str(text);
                output = output_tail(&output);
            })
            .await;
        Ok(CheckRun { outcome, output })
    }
    .await;
    let _ = std::fs::remove_dir_all(&cwd);
    result
}

impl WatchCheck for ModuleHost {
    fn check(&self, env: &CheckEnv, job: &Job, module: &Module, trigger: &Value) -> CheckFuture {
        Box::pin(watch_check(
            self.clone(),
            env.clone(),
            job.clone(),
            module.clone(),
            trigger.clone(),
        ))
    }

    fn host(&self) -> Option<ModuleHost> {
        Some(self.clone())
    }
}

/// The check the shell installs. With no command it refuses, as `configuredWatchCheck` refuses
/// with no host configured; with one it is the module host, its data directory the one the
/// subsystem keeps attachments in and its keychain found on first use.
pub struct NoModuleHost {
    pub command: Option<ModuleHostCommand>,
}

impl NoModuleHost {
    fn installed(&self, env: &CheckEnv) -> Option<ModuleHost> {
        let command = self.command.clone()?;
        let user_data = env.user_data.clone()?;
        Some(ModuleHost::new(
            command,
            user_data,
            KeychainSource::FindOnFirstUse,
        ))
    }
}

impl WatchCheck for NoModuleHost {
    fn check(&self, env: &CheckEnv, job: &Job, module: &Module, trigger: &Value) -> CheckFuture {
        if let Some(host) = self.installed(env) {
            return host.check(env, job, module, trigger);
        }
        let reason = format!(
            "\"{}\" cannot run: EO here has no module host to run it on.",
            module.name
        );
        Box::pin(std::future::ready(Ok(CheckRun {
            outcome: ModuleOutcome::failed(&reason),
            output: String::new(),
        })))
    }

    fn host_for(&self, env: &CheckEnv) -> Option<ModuleHost> {
        self.installed(env)
    }
}

/// `(output + text).slice(-WATCH_CHECK_OUTPUT_LIMIT)`: the last 4000 UTF-16 units.
pub fn output_tail(output: &str) -> String {
    const LIMIT: usize = 4_000;
    let mut units = 0;
    let mut start = output.len();
    for (index, character) in output.char_indices().rev() {
        let width = character.len_utf16();
        if units + width > LIMIT {
            break;
        }
        units += width;
        start = index;
    }
    output[start..].to_owned()
}
