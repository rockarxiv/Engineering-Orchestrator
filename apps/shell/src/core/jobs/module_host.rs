//! What a watch job's check runs its module with: the module host (`modules/runModule.ts`,
//! `node moduleHost.mjs`), behind the seam the TypeScript draws in the same place (`WatchCheck`,
//! `jobs/watch.ts`), so the whole watch intake is testable with a scripted host.
//!
//! The host's protocol is the TypeScript launcher's: the request on stdin, the transcript on
//! fd 3, the result on fd 4 (believed only on the nonce sent on stdin), the answers to
//! `ctx.createItem()` on fd 5 and to `ctx.item()` reads on fd 6, the host's environment its own
//! (`hostEnv`, `SystemRoot` on Windows, the login shell's `PATH`) and the module's handed over in
//! the request. Starting a child with descriptors 3 to 6 open is something only `eo-process`
//! may do (it alone may use `unsafe`, rust/CORE.md §3.6), and `eo-process` has no such launch
//! yet. Until it has, [`ModuleHostCommand`] says which Node and which host would be started, and
//! [`NoModuleHost`] answers each check as the TypeScript answers one with no host configured
//! (`configuredWatchCheck`): a failed check, in the sentence that says so, which the watch's own
//! backoff retries.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use serde_json::Value;

use super::rows::{Job, Module};

/// One finding, as `WatchFindingSchema` parsed it in the host.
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

/// `ModuleOutcome`, as an intake check reads it.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleOutcome {
    /// `{ ok: true, result, detail, findings? }`.
    Answered {
        result: String,
        detail: String,
        findings: Option<Vec<Finding>>,
    },
    /// `{ ok: false, reason }`.
    Failed { reason: String },
}

/// One check that ran: what it answered, and the tail of what the module printed.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRun {
    pub outcome: ModuleOutcome,
    pub output: String,
}

/// What a check resolves with; an error is a check that threw (`The check crashed: …`).
pub type CheckFuture = Pin<Box<dyn Future<Output = Result<CheckRun, String>>>>;

/// `WatchCheck`: runs one intake check of this job's module.
pub trait WatchCheck {
    fn check(&self, job: &Job, module: &Module, trigger: &Value) -> CheckFuture;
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

impl ModuleHostCommand {
    /// The host's own environment, as `runModule` builds it: `hostEnv`, then `SystemRoot` on
    /// Windows (`systemRootEnv`), then the login shell's `PATH` as well as the inherited one
    /// (`searchPath()`, EO-655). The module's own environment travels in the request.
    pub fn host_env(&self, host_env: &[(String, String)]) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = host_env.to_vec();
        let mut set = |name: &str, value: String| {
            env.retain(|(key, _)| key != name);
            env.push((name.to_owned(), value));
        };
        if eo_process::Platform::current() == eo_process::Platform::Win32
            && let Some(root) =
                std::env::var_os("SystemRoot").or_else(|| std::env::var_os("SYSTEMROOT"))
        {
            set("SystemRoot", root.to_string_lossy().into_owned());
        }
        set(
            "PATH",
            eo_process::search_path::search_path(
                &eo_process::search_path::SearchPathOptions::default(),
            ),
        );
        env
    }
}

/// The check while no host can be launched from here: refused, as `configuredWatchCheck` refuses
/// with none configured.
pub struct NoModuleHost {
    pub command: Option<ModuleHostCommand>,
}

impl WatchCheck for NoModuleHost {
    fn check(&self, _job: &Job, module: &Module, _trigger: &Value) -> CheckFuture {
        let reason = format!(
            "\"{}\" cannot run: EO here has no module host to run it on.",
            module.name
        );
        Box::pin(std::future::ready(Ok(CheckRun {
            outcome: ModuleOutcome::Failed { reason },
            output: String::new(),
        })))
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
