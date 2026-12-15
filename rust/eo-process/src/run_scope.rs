//! A run's process tree in a systemd scope of its own (EO-738): `runScope.ts`, ported.
//!
//! Where a systemd user manager is reachable on Linux, the tree a run starts is started by
//! `systemd-run --user --scope` in a transient unit of its own, a sibling of EO's in `app.slice`
//! and never inside it, with the run's `MemoryMax` and `OOMPolicy=stop`: an out-of-memory kill
//! inside the scope stops that scope, all of it, and nothing else.
//!
//! `systemd-run --scope` registers the scope for its own pid and then `exec`s the command, so the
//! process EO spawned *is* the command, now inside the scope before it runs an instruction of its
//! own. The scope's cgroup is then what EO-494's containment is ([`crate::cgroup`]).
//!
//! One spawn site: [`launch_tree`] is the only way a run's tree is planned. Everything that talks
//! to systemd is here, behind [`RunScopes`]. Anywhere else — macOS, Windows, Linux with no
//! systemd user manager to reach, or one that does not delegate the memory controller — a run
//! starts exactly as it did, and [`run_memory_facts`] says the limit does not apply, in the
//! sentence the Guardrails screen shows.

use crate::cgroup::{ContainedLaunch, contained_launch, executable, scope_containment};
use crate::platform::Platform;
use crate::table::js_trim;
use crate::tree::BoxFuture;
use crate::warn::warn;
use crate::{Env, env_var_os, posix_join};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// recorded-literal: the constant RUN_MEMORY_MIN_MB from @eo/core
pub const RUN_MEMORY_MIN_MB: u64 = 256;
/// recorded-literal: the constant RUN_MEMORY_MAX_MB from @eo/core
pub const RUN_MEMORY_MAX_MB: u64 = 1_048_576;

/// What a run's processes are started under (`RunProcessScope` in `@eo/core`): whose they are,
/// and how much memory they may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunProcessScope {
    pub run_id: String,
    pub memory_max_mb: u64,
}

/// How EO knows which process the kernel killed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KilledHow {
    /// The kernel's own log named it.
    Kernel,
    /// The process with the highest OOM score in the scope when EO last looked.
    Ranked,
    /// The scope was gone before EO could look inside it: the process the run started with.
    Launched,
}

impl KilledHow {
    pub fn name(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::Ranked => "ranked",
            Self::Launched => "launched",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KilledProcess {
    pub pid: i64,
    pub name: String,
    pub how: KilledHow,
}

/// What became of a run whose scope ran out of memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOutOfMemory {
    pub run_id: String,
    /// The transient unit, `eo-run-….scope`.
    pub unit: String,
    /// The `MemoryMax` the scope was started with.
    pub memory_max_mb: u64,
    /// True when the run reached its own limit, false when the machine as a whole ran out; `None`
    /// where nothing EO can read says which.
    pub limit_reached: Option<bool>,
    pub killed: Option<KilledProcess>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunScopeAvailability {
    Applies,
    DoesNotApply { reason: String },
}

/// The interface every run's tree is started through (EO-738). One real implementation,
/// [`systemd_run_scopes`]; tests put their own in its place with [`set_run_scopes`].
pub trait RunScopes: Send + Sync {
    /// Whether a run's processes are given a scope of their own on this machine, and if not, why.
    fn availability(&self) -> RunScopeAvailability;
    /// How to start `command args` inside a new scope for the run, or `None` where none can be
    /// made for it — the caller then starts the tree as it always did.
    fn plan(
        &self,
        scope: &RunProcessScope,
        name: &str,
        command: &OsStr,
        args: &[OsString],
        env: Option<&Env>,
        cwd: Option<&Path>,
    ) -> Option<ContainedLaunch>;
    /// Whether any scope of the run ended out of memory. Settles once each of the run's scopes
    /// can say, and never fails.
    fn out_of_memory(&self, run_id: &str) -> BoxFuture<Option<RunOutOfMemory>>;
    /// Files the scopes made under `from` under `to` instead: a warm process adopted by a run.
    fn hand_over(&self, from: &str, to: &str);
}

static CURRENT: Mutex<Option<Arc<dyn RunScopes>>> = Mutex::new(None);

/// The run scopes this process starts trees through.
pub fn run_scopes() -> Arc<dyn RunScopes> {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(scopes) = current.as_ref() {
        return Arc::clone(scopes);
    }
    let scopes = systemd_run_scopes(SystemdRunScopesOptions::default());
    *current = Some(Arc::clone(&scopes));
    scopes
}

/// Seam for tests: starts every tree through `scopes` until the returned function is called.
pub fn set_run_scopes(scopes: Arc<dyn RunScopes>) -> impl FnOnce() {
    let before = CURRENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(scopes);
    move || {
        *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = before;
    }
}

/// Plans how a run's process tree is started — the one place that is decided (EO-738). With a
/// scope, and where [`RunScopes`] can make one, inside a transient systemd scope of the run's
/// own. Otherwise as EO-494 starts it: in a cgroup below EO's own where the machine allows, and
/// as it is anywhere else.
pub fn launch_tree(
    name: &str,
    command: &OsStr,
    args: &[OsString],
    env: Option<&Env>,
    cwd: Option<&Path>,
    scope: Option<&RunProcessScope>,
) -> ContainedLaunch {
    if let Some(scope) = scope
        && let Some(scoped) = run_scopes().plan(scope, name, command, args, env, cwd)
    {
        return scoped;
    }
    contained_launch(name, command, args, env, cwd)
}

/// A module run's host in the run's scope (EO-738): `None` where no scope can be made.
pub fn launch_in_run_scope(
    scope: &RunProcessScope,
    name: &str,
    command: &OsStr,
    args: &[OsString],
    env: Option<&Env>,
    cwd: Option<&Path>,
) -> Option<ContainedLaunch> {
    run_scopes().plan(scope, name, command, args, env, cwd)
}

/// What a warm process's scope must share with the turn that adopts it: its memory limit.
pub fn warm_scope_key(scope: Option<&RunProcessScope>) -> Option<u64> {
    scope.map(|scope| scope.memory_max_mb)
}

/// A process started ahead of its turn, adopted by it: its scope is the run's from now on.
pub fn adopt_warm_scope(warm: Option<&RunProcessScope>, turn: Option<&RunProcessScope>) {
    let (Some(warm), Some(turn)) = (warm, turn) else {
        return;
    };
    if warm.run_id == turn.run_id {
        return;
    }
    run_scopes().hand_over(&warm.run_id, &turn.run_id);
}

/// The variables `systemd-run` finds the user manager through, from `env`, in that order.
pub fn bus_env(env: &Env) -> Vec<(String, String)> {
    ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"]
        .iter()
        .filter_map(|name| {
            let value = env.get(OsStr::new(name))?.to_string_lossy().into_owned();
            (!value.is_empty()).then(|| ((*name).to_string(), value))
        })
        .collect()
}

/// The machine's memory, in whole megabytes.
pub fn machine_memory_mb() -> u64 {
    crate::sys::total_memory() / (1024 * 1024)
}

/// EO's default `runMemoryMaxMb` for a machine (EO-738): three quarters of its memory, shared
/// between as many runs as the global concurrency cap lets run at once, held to the guardrail's
/// own range.
pub fn default_run_memory_max_mb(total_mb: u64, global_concurrency: i64) -> u64 {
    #[allow(clippy::cast_precision_loss)]
    let total = total_mb as f64;
    #[allow(clippy::cast_precision_loss)]
    let share_of = global_concurrency.max(1) as f64;
    let share = ((total * 0.75) / share_of).floor();
    #[allow(clippy::cast_precision_loss)]
    let clamped = share.clamp(RUN_MEMORY_MIN_MB as f64, RUN_MEMORY_MAX_MB as f64);
    // Whole and within the guardrail's range, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mb = clamped as u64;
    mb
}

/// The two guardrails the limit is made of (`Pick<GuardConfigView, …>`).
#[derive(Clone, Copy, Debug)]
pub struct MemoryGuards {
    pub run_memory_max_mb: Option<u64>,
    pub global_concurrency: i64,
}

/// What a run is given: the person's limit where they set one, EO's default for this machine
/// where not.
pub fn effective_run_memory_max_mb(guards: MemoryGuards, total_mb: u64) -> u64 {
    guards
        .run_memory_max_mb
        .unwrap_or_else(|| default_run_memory_max_mb(total_mb, guards.global_concurrency))
}

/// `guards:runMemory`'s answer (`RunMemoryFacts` in `@eo/core`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunMemoryFacts {
    pub applies: bool,
    pub reason: Option<String>,
    pub total_mb: u64,
    pub default_mb: u64,
    pub effective_mb: u64,
}

pub fn run_memory_facts(
    guards: MemoryGuards,
    scopes: &dyn RunScopes,
    total_mb: u64,
) -> RunMemoryFacts {
    let (applies, reason) = match scopes.availability() {
        RunScopeAvailability::Applies => (true, None),
        RunScopeAvailability::DoesNotApply { reason } => (false, Some(reason)),
    };
    RunMemoryFacts {
        applies,
        reason,
        total_mb,
        default_mb: default_run_memory_max_mb(total_mb, guards.global_concurrency),
        effective_mb: effective_run_memory_max_mb(guards, total_mb),
    }
}

// ───────────────────────────── systemd ─────────────────────────────

const CGROUP_ROOT: &str = "/sys/fs/cgroup";
/// How often a live scope is looked at: what it holds, and what its memory events say.
const SAMPLE_MS: u64 = 2_000;
/// The first looks at a new scope, sooner than `SAMPLE_MS`.
const FIRST_LOOKS_MS: [u64; 5] = [25, 100, 250, 500, 1_000];
/// How long a scope that never appeared is waited for before it is given up on.
const NEVER_APPEARED_MS: u64 = 30_000;
/// How long a run's ending waits for its scopes to say how they ended.
const VERDICT_WAIT_MS: u64 = 15_000;
/// How long an out-of-memory report nobody asked for is kept.
const UNCLAIMED_REPORT_MS: u64 = 60 * 60 * 1000;
/// How long a unit still stopping is waited on for its result.
const SETTLE_MS: u64 = 12_000;
/// How long a scope is given to stop after SIGTERM before systemd kills what is left.
const STOP_TIMEOUT: &str = "10s";

#[derive(Clone, Debug)]
struct Manager {
    systemd_run: String,
    systemctl: String,
    journalctl: Option<String>,
    /// The cgroup directory transient scopes in `app.slice` are made in.
    scopes_directory: String,
}

#[derive(Clone, Debug)]
enum Probed {
    Manager(Manager),
    Reason(String),
}

/// Where on `PATH` a program is, or `None`.
fn which(program: &str) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    path.split(':')
        .filter(|directory| !directory.is_empty())
        .map(|directory| posix_join(&[directory, program]))
        .find(|candidate| executable(OsStr::new(candidate), None, None))
}

/// How many probes this process has made: each needs a unit name of its own.
static PROBES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default)]
pub struct SystemdRunScopesOptions {
    /// Extra `-p` properties for every scope — a test's `MemorySwapMax=0`.
    pub properties: Vec<String>,
    /// Seam for tests: `Some(false)` reads no kernel log.
    pub kernel_log: Option<bool>,
}

type Watches = Arc<Mutex<HashMap<String, Vec<Arc<ScopeWatch>>>>>;

struct SystemdRunScopes {
    options: SystemdRunScopesOptions,
    probed: Mutex<Option<Probed>>,
    watches: Watches,
}

/// The real [`RunScopes`]: `systemd-run --user --scope`. Whether it works here is found out once,
/// the first time anybody asks, by starting a scope that does nothing, and said once to the log
/// when it does not.
pub fn systemd_run_scopes(options: SystemdRunScopesOptions) -> Arc<dyn RunScopes> {
    Arc::new(SystemdRunScopes {
        options,
        probed: Mutex::new(None),
        watches: Arc::new(Mutex::new(HashMap::new())),
    })
}

impl SystemdRunScopes {
    fn manager(&self) -> Probed {
        let mut probed = self.probed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = probed.as_ref() {
            return found.clone();
        }
        let mut found = probe(PROBES.fetch_add(1, Ordering::Relaxed) + 1);
        if let Probed::Manager(manager) = &mut found
            && self.options.kernel_log == Some(false)
        {
            manager.journalctl = None;
        }
        if let Probed::Reason(reason) = &found {
            warn(&format!(
                "[eo] a run's processes are not given a memory scope of their own: {reason}. Runs start as they did, and the run memory limit does not apply."
            ));
        }
        *probed = Some(found.clone());
        found
    }
}

impl RunScopes for SystemdRunScopes {
    fn availability(&self) -> RunScopeAvailability {
        match self.manager() {
            Probed::Manager(_) => RunScopeAvailability::Applies,
            Probed::Reason(reason) => RunScopeAvailability::DoesNotApply { reason },
        }
    }

    fn plan(
        &self,
        scope: &RunProcessScope,
        name: &str,
        command: &OsStr,
        args: &[OsString],
        env: Option<&Env>,
        cwd: Option<&Path>,
    ) -> Option<ContainedLaunch> {
        let Probed::Manager(found) = self.manager() else {
            return None;
        };
        // `systemd-run` finds the user manager through these, and the command runs with the same
        // environment. A launch handed one without them is started as before.
        let set = |name: &str| env_var_os(env, name).is_some_and(|value| !value.is_empty());
        if !set("XDG_RUNTIME_DIR") && !set("DBUS_SESSION_BUS_ADDRESS") {
            return None;
        }
        // A command that is not there is spawned as it is, so the caller sees the spawn's own
        // `ENOENT` rather than `systemd-run`'s exit 1.
        if !executable(command, env_var_os(env, "PATH").as_deref(), cwd) {
            return None;
        }
        let unit = format!(
            "eo-run-{}.scope",
            name.strip_prefix("eo-tree-").unwrap_or(name)
        );
        let path = posix_join(&[&found.scopes_directory, &unit]);
        let mut spawned_args: Vec<OsString> = [
            "--user".to_string(),
            "--scope".to_string(),
            "--quiet".to_string(),
            "--slice=app.slice".to_string(),
            format!("--unit={unit}"),
            format!("--description=EO run {}", scope.run_id),
            "-p".to_string(),
            format!("MemoryMax={}M", scope.memory_max_mb),
            "-p".to_string(),
            "OOMPolicy=stop".to_string(),
            "-p".to_string(),
            format!("TimeoutStopSec={STOP_TIMEOUT}"),
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        for property in &self.options.properties {
            spawned_args.push(OsString::from("-p"));
            spawned_args.push(OsString::from(property));
        }
        spawned_args.push(OsString::from("--"));
        spawned_args.push(command.to_os_string());
        spawned_args.extend(args.iter().cloned());
        let watches = Arc::downgrade(&self.watches);
        let scope = scope.clone();
        let launched_name = first_utf16(&posix_basename(&command.to_string_lossy()), 15);
        Some(ContainedLaunch::new(
            OsString::from(&found.systemd_run),
            spawned_args,
            Box::new(move |pid| {
                // Never started; no scope will appear.
                let pid = pid?;
                // What it started as, for a scope that is gone before EO has looked inside it:
                // `systemd-run` execs the command, so the pid is the command's.
                let launched = KilledProcess {
                    pid: i64::from(pid),
                    name: launched_name,
                    how: KilledHow::Launched,
                };
                let watch = ScopeWatch::start(
                    found,
                    scope.clone(),
                    unit,
                    path.clone(),
                    launched,
                    watches.clone(),
                );
                if let Some(watches) = watches.upgrade() {
                    watches
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .entry(scope.run_id.clone())
                        .or_default()
                        .push(watch);
                }
                Some(scope_containment(&path))
            }),
        ))
    }

    fn out_of_memory(&self, run_id: &str) -> BoxFuture<Option<RunOutOfMemory>> {
        let list: Vec<Arc<ScopeWatch>> = self
            .watches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(run_id)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move {
            for watch in list {
                let verdict = tokio::time::timeout(
                    Duration::from_millis(VERDICT_WAIT_MS),
                    Arc::clone(&watch).verdict(),
                )
                .await;
                if let Ok(Some(report)) = verdict {
                    watch.forget();
                    return Some(report);
                }
            }
            None
        })
    }

    fn hand_over(&self, from: &str, to: &str) {
        let mut watches = self.watches.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(moving) = watches.remove(from) else {
            return;
        };
        for watch in &moving {
            *watch.owner.lock().unwrap_or_else(PoisonError::into_inner) = to.to_string();
        }
        watches.entry(to.to_string()).or_default().extend(moving);
    }
}

/// `text.slice(0, count)` in UTF-16 code units.
fn first_utf16(text: &str, count: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(count).collect();
    String::from_utf16_lossy(&units)
}

/// `path.posix.basename`.
fn posix_basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.rsplit('/').next().unwrap_or_default().to_string()
}

/// `path.posix.dirname`.
fn posix_dirname(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let absolute = path.starts_with('/');
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        None => ".".to_string(),
        Some(index) => {
            let head = trimmed[..index].trim_end_matches('/');
            if head.is_empty() {
                if absolute { "/" } else { "." }.to_string()
            } else {
                head.to_string()
            }
        }
    }
}

/// Whether this machine can make a run a scope, found by making one that does nothing.
fn probe(attempt: u64) -> Probed {
    let platform = Platform::current();
    if platform != Platform::Linux {
        let name = match platform {
            Platform::Darwin => "macOS",
            Platform::Win32 => "Windows",
            other => other.name(),
        };
        return Probed::Reason(format!("{name} has no systemd"));
    }
    if !Path::new(&posix_join(&[CGROUP_ROOT, "cgroup.controllers"])).exists() {
        return Probed::Reason("this machine does not use the cgroup v2 hierarchy".to_string());
    }
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !set("XDG_RUNTIME_DIR") && !set("DBUS_SESSION_BUS_ADDRESS") {
        return Probed::Reason(
            "EO was started outside a user session, so there is no systemd user manager to reach"
                .to_string(),
        );
    }
    let (Some(systemd_run), Some(systemctl)) = (which("systemd-run"), which("systemctl")) else {
        return Probed::Reason("systemd-run is not installed".to_string());
    };
    let args = [
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        "--collect".to_string(),
        "--slice=app.slice".to_string(),
        format!("--unit=eo-probe-{}-{attempt}.scope", std::process::id()),
        "--".to_string(),
        "/bin/cat".to_string(),
        "/proc/self/cgroup".to_string(),
    ];
    let output = match exec_file_sync(&systemd_run, &args, Duration::from_millis(5_000)) {
        Ok(output) => output,
        Err(said) => {
            return Probed::Reason(format!(
                "the systemd user manager could not be reached ({said})"
            ));
        }
    };
    let Some(line) = output.split('\n').find(|entry| entry.starts_with("0::")) else {
        return Probed::Reason("a scope systemd started reported no cgroup v2 path".to_string());
    };
    let scopes_directory = posix_join(&[
        CGROUP_ROOT,
        &posix_dirname(js_trim(line.get(3..).unwrap_or_default())),
    ]);
    // Unreadable is the same as not delegated.
    let delegated =
        std::fs::read_to_string(posix_join(&[&scopes_directory, "cgroup.subtree_control"]))
            .unwrap_or_default();
    if !delegated
        .split(crate::table::is_js_space)
        .any(|controller| controller == "memory")
    {
        return Probed::Reason(
            "the systemd user manager does not have the memory controller, so a limit would not be enforced"
                .to_string(),
        );
    }
    Probed::Manager(Manager {
        systemd_run,
        systemctl,
        journalctl: which("journalctl"),
        scopes_directory,
    })
}

/// `execFileSync(file, args, { encoding: "utf8", timeout, stdio: ["ignore", "pipe", "pipe"] })`:
/// its stdout, or what the probe's failure says — the first line of what it wrote to stderr,
/// else the message Node's error carries.
fn exec_file_sync(file: &str, args: &[String], timeout: Duration) -> Result<String, String> {
    let mut command = std::process::Command::new(file);
    command.args(args).stdin(std::process::Stdio::null());
    crate::sys::hide_window_std(&mut command);
    let said = |stderr: &[u8], message: String| {
        let stderr = String::from_utf8_lossy(stderr);
        let stderr = js_trim(&stderr);
        if stderr.is_empty() {
            message
        } else {
            stderr.split('\n').next().unwrap_or_default().to_string()
        }
    };
    let run = match crate::run_command::run_within(&mut command, timeout) {
        Ok(run) => run,
        Err(error) => {
            return Err(format!(
                "spawnSync {file} {}",
                crate::sys::error_code(&error)
            ));
        }
    };
    if run.timed_out {
        return Err(said(&run.stderr, format!("spawnSync {file} ETIMEDOUT")));
    }
    if !run.status.is_some_and(|status| status.success()) {
        let line = std::iter::once(file.to_string())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        return Err(said(&run.stderr, format!("Command failed: {line}")));
    }
    Ok(String::from_utf8_lossy(&run.stdout).into_owned())
}

/// `memory.events`, as numbers.
fn memory_events(path: &str) -> Option<HashMap<String, f64>> {
    let text = std::fs::read_to_string(posix_join(&[path, "memory.events"])).ok()?;
    let mut events = HashMap::new();
    for line in text.split('\n') {
        let mut words = js_trim(line).split(crate::table::is_js_space);
        if let (Some(key), Some(value)) = (words.next(), words.next())
            && !key.is_empty()
        {
            events.insert(key.to_string(), js_number(value));
        }
    }
    Some(events)
}

/// `Number(text)` for a counter: NaN where it is not a number.
fn js_number(text: &str) -> f64 {
    let text = js_trim(text);
    if text.is_empty() {
        return 0.0;
    }
    text.parse().unwrap_or(f64::NAN)
}

fn counted(events: &HashMap<String, f64>) -> f64 {
    events.get("oom_kill").copied().unwrap_or(0.0)
        + events.get("oom_group_kill").copied().unwrap_or(0.0)
}

fn read_proc(pid: i64, file: &str) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/{file}"))
        .ok()
        .map(|text| js_trim(&text).to_string())
}

/// `execFile(program, args, { timeout: 5000 })`: its stdout, or `None`.
async fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::sys::hide_window(&mut command);
    let output = tokio::time::timeout(Duration::from_millis(5_000), command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

/// One scope, watched from the moment its process is spawned until systemd has said how it
/// ended: a few looks in its first second, then every `SAMPLE_MS`, for which process in it the
/// kernel would pick first, and its memory events; once its cgroup has gone, systemd is asked for
/// the unit's `Result` — `oom-kill` is what an OOM kill inside it ends as — and a failed unit is
/// reset so it does not linger.
struct ScopeWatch {
    /// The run the scope is filed under: a warm-up's until a run adopts it.
    owner: Mutex<String>,
    manager: Manager,
    scope: RunProcessScope,
    unit: String,
    path: String,
    started_at: u128,
    appeared: AtomicBool,
    events: Mutex<HashMap<String, f64>>,
    likeliest: Mutex<KilledProcess>,
    ending_started: AtomicBool,
    ending: tokio::sync::OnceCell<Option<RunOutOfMemory>>,
    timer: Mutex<Option<tokio::task::AbortHandle>>,
    expiry: Mutex<Option<tokio::task::AbortHandle>>,
    forgotten: AtomicBool,
    watches: Weak<Mutex<HashMap<String, Vec<Arc<ScopeWatch>>>>>,
}

impl ScopeWatch {
    fn start(
        manager: Manager,
        scope: RunProcessScope,
        unit: String,
        path: String,
        launched: KilledProcess,
        watches: Weak<Mutex<HashMap<String, Vec<Arc<ScopeWatch>>>>>,
    ) -> Arc<Self> {
        let watch = Arc::new(Self {
            owner: Mutex::new(scope.run_id.clone()),
            manager,
            scope,
            unit,
            path,
            started_at: now_ms(),
            appeared: AtomicBool::new(false),
            events: Mutex::new(HashMap::new()),
            likeliest: Mutex::new(launched),
            ending_started: AtomicBool::new(false),
            ending: tokio::sync::OnceCell::new(),
            timer: Mutex::new(None),
            expiry: Mutex::new(None),
            forgotten: AtomicBool::new(false),
            watches,
        });
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let watched = Arc::downgrade(&watch);
            let task = runtime.spawn(async move {
                let began = tokio::time::Instant::now();
                let mut schedule: Vec<u64> = FIRST_LOOKS_MS.to_vec();
                let mut next = SAMPLE_MS;
                loop {
                    let at = if schedule.is_empty() {
                        let at = next;
                        next += SAMPLE_MS;
                        at
                    } else {
                        schedule.remove(0)
                    };
                    tokio::time::sleep_until(began + Duration::from_millis(at)).await;
                    let Some(watch) = watched.upgrade() else {
                        return;
                    };
                    if watch.look() {
                        tokio::spawn(async move {
                            watch.end().await;
                        });
                        return;
                    }
                }
            });
            *watch.timer.lock().unwrap_or_else(PoisonError::into_inner) = Some(task.abort_handle());
        }
        watch
    }

    /// Whether this scope ended out of memory, as soon as that can be said.
    async fn verdict(self: Arc<Self>) -> Option<RunOutOfMemory> {
        if self.ending_started.load(Ordering::SeqCst) {
            return self.end().await;
        }
        // Still there: what the kernel has counted in it so far is the answer. Gone, and
        // systemd's word on the unit is.
        let events = if Path::new(&self.path).exists() {
            memory_events(&self.path)
        } else {
            None
        };
        let Some(events) = events else {
            return self.end().await;
        };
        if self.look() {
            let ending = Arc::clone(&self);
            tokio::spawn(async move {
                ending.end().await;
            });
        }
        if counted(&events) == 0.0 {
            return None;
        }
        Some(self.report(&events).await)
    }

    /// Stops keeping a report somebody has now read.
    fn forget(&self) {
        self.forgotten.store(true, Ordering::SeqCst);
        if let Some(expiry) = self
            .expiry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            expiry.abort();
        }
        self.on_forget();
    }

    fn on_forget(&self) {
        let Some(watches) = self.watches.upgrade() else {
            return;
        };
        let owner = self
            .owner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut watches = watches.lock().unwrap_or_else(PoisonError::into_inner);
        let list: Vec<Arc<ScopeWatch>> = watches
            .get(&owner)
            .map(|list| {
                list.iter()
                    .filter(|other| !std::ptr::eq(other.as_ref(), self))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if list.is_empty() {
            watches.remove(&owner);
        } else {
            watches.insert(owner, list);
        }
    }

    /// One look; true when the scope has gone and its ending should be asked for.
    fn look(&self) -> bool {
        if self.ending_started.load(Ordering::SeqCst) {
            return false;
        }
        if !Path::new(&self.path).exists() {
            let waited = now_ms().saturating_sub(self.started_at);
            return self.appeared.load(Ordering::SeqCst) || waited > u128::from(NEVER_APPEARED_MS);
        }
        self.appeared.store(true, Ordering::SeqCst);
        if let Some(events) = memory_events(&self.path) {
            *self.events.lock().unwrap_or_else(PoisonError::into_inner) = events;
        }
        let mut best: Option<(i64, String, f64)> = None;
        for pid in crate::cgroup::containment(&self.path).pids() {
            let score = read_proc(pid, "oom_score").map_or(f64::NAN, |text| js_number(&text));
            let Some(name) = read_proc(pid, "comm") else {
                continue;
            };
            if score.is_nan() {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, top)| score > *top) {
                best = Some((pid, name, score));
            }
        }
        if let Some((pid, name, _)) = best {
            *self
                .likeliest
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = KilledProcess {
                pid,
                name,
                how: KilledHow::Ranked,
            };
        }
        false
    }

    /// The unit has gone, or never came: what systemd says it ended as.
    async fn end(self: Arc<Self>) -> Option<RunOutOfMemory> {
        self.ending_started.store(true, Ordering::SeqCst);
        if let Some(timer) = self
            .timer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            timer.abort();
        }
        let watch = Arc::clone(&self);
        self.ending
            .get_or_init(|| async move { watch.settle().await })
            .await
            .clone()
    }

    async fn settle(self: Arc<Self>) -> Option<RunOutOfMemory> {
        // A unit still stopping has not settled its result yet.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(SETTLE_MS);
        let mut result;
        loop {
            let shown = run(
                &self.manager.systemctl,
                &[
                    "--user",
                    "show",
                    "--property=ActiveState,Result",
                    "--value",
                    &self.unit,
                ],
            )
            .await
            .unwrap_or_default();
            let mut lines = shown.split('\n').map(js_trim);
            let state = lines.next().unwrap_or_default().to_string();
            result = lines.next().unwrap_or_default().to_string();
            let settling =
                ["active", "activating", "deactivating", "reloading"].contains(&state.as_str());
            if !settling || tokio::time::Instant::now() > deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !result.is_empty() && result != "success" {
            run(
                &self.manager.systemctl,
                &["--user", "reset-failed", &self.unit],
            )
            .await;
        }
        let events = self
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let counted_any = counted(&events) > 0.0;
        if result != "oom-kill" && !counted_any {
            self.on_forget();
            return None;
        }
        let report = self.report(&events).await;
        // Kept for the run's ending to read; let go of if it never does.
        if !self.forgotten.load(Ordering::SeqCst) {
            let watched = Arc::downgrade(&self);
            let expiry = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(UNCLAIMED_REPORT_MS)).await;
                if let Some(watch) = watched.upgrade() {
                    watch.on_forget();
                }
            });
            *self.expiry.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(expiry.abort_handle());
        }
        Some(report)
    }

    async fn report(&self, events: &HashMap<String, f64>) -> RunOutOfMemory {
        let kernel = self.read_kernel_log().await;
        let likeliest = self
            .likeliest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let limit_reached = match &kernel {
            Some((reached, _)) => Some(*reached),
            None => (events.get("oom").copied().unwrap_or(0.0) > 0.0).then_some(true),
        };
        RunOutOfMemory {
            run_id: self
                .owner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            unit: self.unit.clone(),
            memory_max_mb: self.scope.memory_max_mb,
            limit_reached,
            killed: Some(kernel.map_or(likeliest, |(_, killed)| killed)),
        }
    }

    /// The kernel's own line for the kill, where this user may read the kernel log.
    async fn read_kernel_log(&self) -> Option<(bool, KilledProcess)> {
        let journalctl = self.manager.journalctl.as_ref()?;
        #[allow(clippy::cast_possible_wrap)]
        let since = (self.started_at / 1000) as i128 - 1;
        let since = format!("--since=@{since}");
        let log = run(journalctl, &["-k", "-q", "-o", "cat", "--no-pager", &since]).await?;
        let cgroup = self
            .path
            .get(CGROUP_ROOT.len()..)
            .unwrap_or_default()
            .to_string();
        let within = |memcg: &str| memcg == cgroup || memcg.starts_with(&format!("{cgroup}/"));
        for line in log.split('\n') {
            let Some(kill) = oom_kill_line(line) else {
                continue;
            };
            if !within(&kill.task_memcg) {
                continue;
            }
            return Some((
                within(&kill.oom_memcg),
                KilledProcess {
                    pid: kill.pid,
                    name: kill.task,
                    how: KilledHow::Kernel,
                },
            ));
        }
        None
    }
}

struct OomKill {
    oom_memcg: String,
    task_memcg: String,
    task: String,
    pid: i64,
}

/// `/oom-kill:.*\boom_memcg=([^,]*),task_memcg=([^,]*),task=([^,]*),pid=(\d+)/` on one line:
/// the leftmost `oom-kill:`, and, `.*` being greedy, the last `oom_memcg=` after it from which
/// the rest matches.
fn oom_kill_line(line: &str) -> Option<OomKill> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (start, _) in line.match_indices("oom-kill:") {
        let after = start + "oom-kill:".len();
        let rest = line.get(after..).unwrap_or_default();
        let mut candidates: Vec<usize> = rest
            .match_indices("oom_memcg=")
            .map(|(at, _)| after + at)
            .collect();
        candidates.reverse();
        for at in candidates {
            if line[..at].chars().next_back().is_some_and(is_word) {
                continue;
            }
            if let Some(kill) =
                oom_kill_fields(line.get(at + "oom_memcg=".len()..).unwrap_or_default())
            {
                return Some(kill);
            }
        }
    }
    None
}

fn oom_kill_fields(text: &str) -> Option<OomKill> {
    let (oom_memcg, rest) = text.split_once(',')?;
    let rest = rest.strip_prefix("task_memcg=")?;
    let (task_memcg, rest) = rest.split_once(',')?;
    let rest = rest.strip_prefix("task=")?;
    let (task, rest) = rest.split_once(',')?;
    let rest = rest.strip_prefix("pid=")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    Some(OomKill {
        oom_memcg: oom_memcg.to_string(),
        task_memcg: task_memcg.to_string(),
        task: task.to_string(),
        pid: digits.parse().unwrap_or(crate::table::NOT_A_PID),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_three_quarters_shared_across_the_cap() {
        assert_eq!(default_run_memory_max_mb(15_217, 3), 3_804);
        assert_eq!(default_run_memory_max_mb(15_217, 1), 11_412);
        assert_eq!(default_run_memory_max_mb(16_384, 4), 3_072);
        assert_eq!(default_run_memory_max_mb(1_024, 16), RUN_MEMORY_MIN_MB);
        assert_eq!(
            default_run_memory_max_mb(4 * RUN_MEMORY_MAX_MB, 1),
            RUN_MEMORY_MAX_MB
        );
        let guards = |set| MemoryGuards {
            run_memory_max_mb: set,
            global_concurrency: 2,
        };
        assert_eq!(effective_run_memory_max_mb(guards(None), 8_192), 3_072);
        assert_eq!(
            effective_run_memory_max_mb(guards(Some(6_000)), 8_192),
            6_000
        );
    }

    struct Nowhere;

    impl RunScopes for Nowhere {
        fn availability(&self) -> RunScopeAvailability {
            RunScopeAvailability::DoesNotApply {
                reason: "macOS has no systemd".to_string(),
            }
        }
        fn plan(
            &self,
            _: &RunProcessScope,
            _: &str,
            _: &OsStr,
            _: &[OsString],
            _: Option<&Env>,
            _: Option<&Path>,
        ) -> Option<ContainedLaunch> {
            None
        }
        fn out_of_memory(&self, _: &str) -> BoxFuture<Option<RunOutOfMemory>> {
            Box::pin(async { None })
        }
        fn hand_over(&self, _: &str, _: &str) {}
    }

    #[test]
    fn says_the_facts_the_way_the_guardrails_screen_reads_them() {
        let facts = run_memory_facts(
            MemoryGuards {
                run_memory_max_mb: None,
                global_concurrency: 2,
            },
            &Nowhere,
            8_192,
        );
        assert_eq!(
            facts,
            RunMemoryFacts {
                applies: false,
                reason: Some("macOS has no systemd".to_string()),
                total_mb: 8_192,
                default_mb: 3_072,
                effective_mb: 3_072,
            }
        );
    }

    #[test]
    fn reads_the_kernels_line_for_a_kill() {
        let line = "Memory cgroup out of memory: oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=/,mems_allowed=0,oom_memcg=/user.slice/app.slice/eo-run-x.scope,task_memcg=/user.slice/app.slice/eo-run-x.scope/sub,task=node,pid=4242,uid=1000";
        let kill = oom_kill_line(line);
        assert!(
            kill.as_ref()
                .is_some_and(|kill| kill.pid == 4242 && kill.task == "node")
        );
        assert!(kill.is_some_and(|kill| kill.task_memcg.ends_with("/sub")));
        assert!(oom_kill_line("oom-kill:noboom_memcg=a,task_memcg=b,task=c,pid=1").is_none());
    }

    #[test]
    fn names_paths_as_node_does() {
        assert_eq!(
            posix_dirname("/user.slice/app.slice/eo-probe.scope"),
            "/user.slice/app.slice"
        );
        assert_eq!(posix_dirname("/x"), "/");
        assert_eq!(posix_dirname("/"), "/");
        assert_eq!(
            posix_basename("/opt/agent/claude-code-cli"),
            "claude-code-cli"
        );
        assert_eq!(first_utf16("claude-code-cli-long", 15), "claude-code-cli");
    }

    #[test]
    fn the_unit_is_named_from_the_tree() {
        assert_eq!(
            format!(
                "eo-run-{}.scope",
                "eo-tree-abc"
                    .strip_prefix("eo-tree-")
                    .unwrap_or("eo-tree-abc")
            ),
            "eo-run-abc.scope"
        );
    }
}
