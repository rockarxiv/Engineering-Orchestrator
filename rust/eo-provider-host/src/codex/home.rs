//! A Codex agent's own Codex home (EO-378, EO-829; `providers/codexHome.ts`), kept in the host
//! where every Codex process EO starts now runs: made ready before each turn, held while an
//! app-server runs in it (`homesInUse`), and swept once nobody uses it (`sweepCodexHomes`, with
//! `retiringNow`), the sweep's claim and a preparation never running at once.
//!
//! The TypeScript is synchronous where a preparation and a claim must not interleave, and the
//! event loop made each one step. Here they take `STEP`, a lock the sweep holds from asking
//! Node whether a home is still kept to renaming it out of use, so a preparation that follows a
//! decision Node has just made runs after the rename, as it would have after the synchronous
//! step.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use serde_json::{Value, json};

use crate::paths::{join, resolve};

pub const CREDENTIAL_FILE: &str = "auth.json";
pub const SESSIONS_DIRECTORY: &str = "sessions";
pub const SIDE_CALL_HOME: &str = "side-calls";
pub const AGENT_HOME: &str = "agent";
pub const RETIRING_PREFIX: &str = ".retiring-";
pub const DEVELOPER_MODE_PROBLEM: &str = "Windows lets EO link your Codex sign-in into it only where Developer Mode is on, and it is not. Turn Developer Mode on in Windows Settings (System, For developers).";

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `homesInUse`: how many Codex processes EO started run in each home, by its resolved path.
static IN_USE: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);
/// `retiringNow`.
static RETIRING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
/// One preparation or one claim at a time (see the module's note).
pub static STEP: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(tokio::sync::Mutex::default);

fn key(path: &str) -> String {
    resolve(
        path,
        &std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

/// `holdCodexHome`: held until the returned guard is dropped.
pub struct Held(String);

pub fn hold(path: &str) -> Held {
    let key = key(path);
    *lock(&IN_USE).entry(key.clone()).or_insert(0) += 1;
    Held(key)
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut held = lock(&IN_USE);
        if let Some(count) = held.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.0);
            }
        }
    }
}

/// `codexHomeInUse`: a Codex process EO started runs in `path`, or in a home under it.
pub fn in_use(path: &str) -> bool {
    let key = key(path);
    let sep = std::path::MAIN_SEPARATOR;
    let under = if key.ends_with(sep) {
        key.clone()
    } else {
        format!("{key}{sep}")
    };
    lock(&IN_USE)
        .keys()
        .any(|held| *held == key || held.starts_with(&under))
}

fn code_span(text: &str) -> String {
    desktop_codespan_rs::port::code_span(text.to_string()).unwrap_or_else(|_| text.to_string())
}

/// What Node says of a failed filesystem call (`error.message`): libuv's code and words, the call
/// and the path.
pub fn fs_message(error: &std::io::Error, syscall: &str, path: &str) -> String {
    let said = match error.raw_os_error() {
        Some(1) => "EPERM: operation not permitted",
        Some(2) => "ENOENT: no such file or directory",
        Some(13) => "EACCES: permission denied",
        Some(16) => "EBUSY: resource busy or locked",
        Some(17) => "EEXIST: file already exists",
        Some(18) => "EXDEV: cross-device link not permitted",
        Some(20) => "ENOTDIR: not a directory",
        Some(21) => "EISDIR: illegal operation on a directory",
        Some(30) => "EROFS: read-only file system",
        Some(39) => "ENOTEMPTY: directory not empty",
        Some(40) => "ELOOP: too many symbolic links encountered",
        _ => return format!("{error}, {syscall} '{path}'"),
    };
    format!("{said}, {syscall} '{path}'")
}

fn missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

#[derive(Clone, Copy)]
struct Stat {
    link: bool,
    file: bool,
    directory: bool,
}

fn lstat(path: &str) -> Option<Stat> {
    fs::symlink_metadata(path).ok().map(|m| Stat {
        link: m.file_type().is_symlink(),
        file: m.is_file(),
        directory: m.is_dir(),
    })
}

fn readlink(path: &str) -> Option<String> {
    fs::read_link(path)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

fn unlink(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let removed = if lstat(path).is_some_and(|s| s.directory) {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        };
        removed.map_err(|e| fs_message(&e, "unlink", path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path).map_err(|e| fs_message(&e, "unlink", path))
    }
}

fn rm_recursive(path: &str) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if missing(&e) => Ok(()),
        Err(e) => Err(fs_message(&e, "rm", path)),
    }
}

fn mkdir_p(path: &str) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| fs_message(&e, "mkdir", path))
}

fn symlink(target: &str, link: &str, directory: bool) -> Result<(), std::io::Error> {
    #[cfg(unix)]
    {
        let _ = directory;
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        // The TypeScript made `sessions` a junction, which needs no privilege; the standard
        // library makes symbolic links only (rust/CORE.md, "Where W6 stands": not on Windows).
        if directory {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
}

fn rename(from: &str, to: &str) -> Result<(), std::io::Error> {
    fs::rename(from, to)
}

/// The person whose home Node runs as: `CODEX_HOME` and `os.homedir()`, as Node read them.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub codex_home: Option<String>,
    pub home: String,
    pub cwd: String,
}

impl Person {
    pub fn of(node: &crate::node::NodeContext) -> Self {
        Self {
            codex_home: node
                .env
                .get("CODEX_HOME")
                .and_then(Value::as_str)
                .map(str::to_string),
            home: node.home.clone(),
            cwd: node.cwd.clone(),
        }
    }

    /// `personCodexHome`.
    pub fn codex_home(&self) -> String {
        match self
            .codex_home
            .as_deref()
            .map(crate::text::js_trim)
            .filter(|n| !n.is_empty())
        {
            Some(named) => resolve(named, &self.cwd),
            None => join(&[&self.home, ".codex"]),
        }
    }
}

fn safe_segment(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `agentCodexHomePath`.
pub fn home_path(root: &str, agent: &str, item: Option<&str>) -> Result<String, String> {
    if !safe_segment(agent) {
        return Err(format!(
            "Not an agent id EO would name a directory after: {}",
            json!(agent)
        ));
    }
    if agent == SIDE_CALL_HOME {
        return Ok(join(&[root, agent]));
    }
    if let Some(item) = item
        && (!safe_segment(item) || item == AGENT_HOME)
    {
        return Err(format!(
            "Not an item id EO would name a directory after: {}",
            json!(item)
        ));
    }
    Ok(join(&[root, agent, item.unwrap_or(AGENT_HOME)]))
}

fn real_sessions_problem(sessions_path: &str, sessions: Stat, home: &str) -> String {
    format!(
        "{} is a real {} rather than a link, so EO left {} alone rather than delete what is in it",
        code_span(sessions_path),
        if sessions.directory {
            "directory"
        } else {
            "file"
        },
        code_span(home)
    )
}

fn is_home_of_its_own(path: &str) -> bool {
    lstat(&join(&[path, SESSIONS_DIRECTORY])).is_some()
        || lstat(&join(&[path, CREDENTIAL_FILE])).is_some()
}

fn retiring_name(name: &str) -> String {
    format!("{RETIRING_PREFIX}{name}-{}", crate::codex::uuid::v7())
}

/// `prepareAgentDirectory`.
fn prepare_agent_directory(root: &str, agent: &str) -> Option<String> {
    let container = join(&[root, agent]);
    let made: Result<(), String> = (|| {
        match lstat(&container) {
            Some(existing) if existing.link || !existing.directory => unlink(&container)?,
            Some(_) if is_home_of_its_own(&container) && !in_use(&container) => {
                let sessions_path = join(&[&container, SESSIONS_DIRECTORY]);
                if let Some(sessions) = lstat(&sessions_path).filter(|s| !s.link) {
                    return Err(format!(
                        "\u{0}{}",
                        real_sessions_problem(&sessions_path, sessions, &container)
                    ));
                }
                let retiring = join(&[root, &retiring_name(agent)]);
                rename(&container, &retiring).map_err(|e| fs_message(&e, "rename", &container))?;
            }
            _ => {}
        }
        mkdir_p(&container)?;
        match lstat(&container) {
            Some(made) if !made.link && made.directory => Ok(()),
            _ => Err("it is not a real directory".into()),
        }
    })();
    match made {
        Ok(()) => None,
        // The real-`sessions` refusal is said as it is, not as a failure to create.
        Err(problem) if problem.starts_with('\u{0}') => Some(problem[1..].to_string()),
        Err(error) => Some(format!(
            "EO could not create {}: {}",
            code_span(&container),
            code_span(&error)
        )),
    }
}

/// `KEPT_IN_HOME`: Codex's own state, which a scrub leaves.
fn kept_in_home(name: &str) -> bool {
    name.ends_with(".sqlite")
        || name.ends_with(".sqlite-shm")
        || name.ends_with(".sqlite-wal")
        || matches!(
            name,
            "installation_id"
                | "models_cache.json"
                | "version.json"
                | "history.jsonl"
                | "session_index.jsonl"
                | ".sandbox_migration"
                | ".sqlite-maintenance.lock"
                | "cache"
                | "log"
                | "tmp"
                | ".tmp"
                | "shell_snapshots"
                | "thread-writer-locks"
        )
}

/// `scrubCodexHome`.
fn scrub(path: &str) -> Option<String> {
    let names: Vec<String> = match fs::read_dir(path) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) => {
            return Some(format!(
                "EO could not read {}: {}",
                code_span(path),
                code_span(&fs_message(&e, "scandir", path))
            ));
        }
    };
    for name in names {
        if name == SESSIONS_DIRECTORY || name == CREDENTIAL_FILE || kept_in_home(&name) {
            continue;
        }
        let entry = join(&[path, &name]);
        let removed = match lstat(&entry) {
            Some(stat) if stat.directory && !stat.link => rm_recursive(&entry),
            Some(_) => unlink(&entry),
            None => Err(fs_message(
                &std::io::Error::from_raw_os_error(2),
                "lstat",
                &entry,
            )),
        };
        if let Err(error) = removed {
            return Some(format!(
                "EO could not remove {}, which an earlier turn left in this agent's Codex home and Codex would read as configuration: {}",
                code_span(&entry),
                code_span(&error)
            ));
        }
    }
    None
}

fn same_path(actual: Option<String>, expected: &str, cwd: &str) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let clean = |p: &str| resolve(p.strip_prefix("\\\\?\\").unwrap_or(p), cwd);
    if cfg!(windows) {
        clean(&actual).to_lowercase() == clean(expected).to_lowercase()
    } else {
        clean(&actual) == clean(expected)
    }
}

/// `linkSessions`.
fn link_sessions(target: &str, link: &str, cwd: &str) -> Option<String> {
    if let Err(error) = mkdir_p(target) {
        return Some(format!(
            "EO could not create {}, where Codex keeps the conversations it resumes: {}",
            code_span(target),
            code_span(&error)
        ));
    }
    if let Some(existing) = lstat(link) {
        if !existing.link {
            return Some(format!(
                "{} is a real directory rather than a link to {}, so threads started elsewhere would not resume there. EO did not make it and will not delete it; move it aside and reply here to retry.",
                code_span(link),
                code_span(target)
            ));
        }
        if same_path(readlink(link), target, cwd) {
            return None;
        }
        if let Err(error) = unlink(link) {
            return Some(format!(
                "EO could not replace the stale link at {}: {}",
                code_span(link),
                code_span(&error)
            ));
        }
    }
    match symlink(target, link, true) {
        Ok(()) => None,
        Err(e) => Some(format!(
            "EO could not link {} to {}, where Codex keeps the conversations it resumes: {}",
            code_span(link),
            code_span(target),
            code_span(&fs_message(&e, "symlink", target))
        )),
    }
}

enum Credential {
    Carried,
    Absent,
    Problem {
        problem: String,
        developer_mode: bool,
    },
}

/// `symlinkCredential`.
fn symlink_credential(target: &str, link: &str, cwd: &str) -> Credential {
    let existing = lstat(link);
    let right = existing.is_some_and(|e| e.link) && same_path(readlink(link), target, cwd);
    if !right {
        if existing.is_some()
            && let Err(error) = unlink(link)
        {
            return Credential::Problem {
                problem: format!(
                    "EO could not replace {} with a link to your Codex sign-in at {}: {}",
                    code_span(link),
                    code_span(target),
                    code_span(&error)
                ),
                developer_mode: false,
            };
        }
        if let Err(e) = symlink(target, link, false) {
            if cfg!(windows) && e.raw_os_error() == Some(1314) {
                return Credential::Problem {
                    problem: DEVELOPER_MODE_PROBLEM.into(),
                    developer_mode: true,
                };
            }
            return Credential::Problem {
                problem: format!(
                    "EO could not link {} to your Codex sign-in at {}: {}",
                    code_span(link),
                    code_span(target),
                    code_span(&fs_message(&e, "symlink", target))
                ),
                developer_mode: false,
            };
        }
    }
    if Path::new(target).exists() {
        Credential::Carried
    } else {
        Credential::Absent
    }
}

/// `dropCredentialThatIsNotALinkSync`.
fn drop_credential_not_link(credential: &str) -> Option<String> {
    let stat = lstat(credential)?;
    if stat.link || !stat.file {
        return None;
    }
    unlink(credential).err().map(|error| {
        format!(
            "EO could not remove {}, a hard link to your Codex sign-in that an earlier version of EO made: {}",
            code_span(credential),
            code_span(&error)
        )
    })
}

/// `prepareCodexHome`'s answer.
pub enum Preparation {
    Ready {
        path: String,
        credential: &'static str,
        credential_path: String,
    },
    Failed {
        problem: String,
        developer_mode: bool,
        clearing: bool,
    },
}

/// `prepareCodexHome`.
fn prepare(root: &str, agent: &str, item: Option<&str>, person: &str, cwd: &str) -> Preparation {
    let failed = |problem: String| Preparation::Failed {
        problem,
        developer_mode: false,
        clearing: false,
    };
    let path = match home_path(root, agent, item) {
        Ok(path) => path,
        Err(error) => return failed(error),
    };
    let credential_path = join(&[person, CREDENTIAL_FILE]);
    if agent != SIDE_CALL_HOME
        && let Some(problem) = prepare_agent_directory(root, agent)
    {
        return failed(problem);
    }
    let made: Result<(), String> = (|| {
        if let Some(existing) = lstat(&path)
            && (existing.link || !existing.directory)
        {
            unlink(&path)?;
        }
        mkdir_p(&path)?;
        match lstat(&path) {
            Some(made) if !made.link && made.directory => Ok(()),
            _ => Err("it is not a real directory".into()),
        }
    })();
    if let Err(error) = made {
        return failed(format!(
            "EO could not create {}: {}",
            code_span(&path),
            code_span(&error)
        ));
    }
    if !in_use(&path)
        && let Some(problem) = scrub(&path)
    {
        return Preparation::Failed {
            problem,
            developer_mode: false,
            clearing: true,
        };
    }
    if let Some(problem) = drop_credential_not_link(&join(&[&path, CREDENTIAL_FILE])) {
        return Preparation::Failed {
            problem,
            developer_mode: false,
            clearing: true,
        };
    }
    if let Some(problem) = link_sessions(
        &join(&[person, SESSIONS_DIRECTORY]),
        &join(&[&path, SESSIONS_DIRECTORY]),
        cwd,
    ) {
        return failed(problem);
    }
    match symlink_credential(&credential_path, &join(&[&path, CREDENTIAL_FILE]), cwd) {
        Credential::Problem {
            problem,
            developer_mode,
        } => Preparation::Failed {
            problem,
            developer_mode,
            clearing: false,
        },
        Credential::Carried => Preparation::Ready {
            path,
            credential: "carried",
            credential_path,
        },
        Credential::Absent => Preparation::Ready {
            path,
            credential: "absent",
            credential_path,
        },
    }
}

/// `removeCodexHome`.
fn remove_home(path: &str) -> Result<(), String> {
    let Some(home) = lstat(path) else {
        return Ok(());
    };
    if home.link || !home.directory {
        return unlink(path);
    }
    let sessions_path = join(&[path, SESSIONS_DIRECTORY]);
    let sessions = lstat(&sessions_path);
    if let Some(sessions) = sessions.filter(|s| !s.link) {
        return Err(real_sessions_problem(&sessions_path, sessions, path));
    }
    if sessions.is_some() {
        unlink(&sessions_path)?;
    }
    let credential = join(&[path, CREDENTIAL_FILE]);
    if lstat(&credential).is_some_and(|s| s.link || s.file) {
        unlink(&credential)?;
    }
    if lstat(&sessions_path).is_some() {
        return Err(format!("{sessions_path} could not be unlinked"));
    }
    rm_recursive(path)
}

/// `codexCredentialStore`: the top-level `cli_auth_credentials_store` of the person's
/// `config.toml`, `file` when it says nothing.
fn credential_store(text: Option<&str>) -> String {
    let Some(text) = text else {
        return "file".into();
    };
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim_start_matches(crate::text::is_js_space);
        if trimmed.starts_with('[') {
            break;
        }
        let Some(rest) = trimmed.strip_prefix("cli_auth_credentials_store") else {
            continue;
        };
        let rest = rest.trim_start_matches(crate::text::is_js_space);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches(crate::text::is_js_space);
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let inner = &rest[1..];
        let Some(end) = inner.find(['"', '\'']) else {
            continue;
        };
        let _ = quote;
        return crate::text::js_trim(&inner[..end]).to_lowercase();
    }
    "file".into()
}

/// `signInIsInKeyring`.
pub fn sign_in_in_keyring(person_home: &str) -> bool {
    let text = fs::read_to_string(join(&[person_home, "config.toml"])).ok();
    matches!(
        credential_store(text.as_deref()).as_str(),
        "keyring" | "auto"
    )
}

/// `chooseCodexHome`'s answer, as Node reads it.
pub enum Choice {
    Own {
        path: String,
        credential: &'static str,
        credential_path: String,
    },
    Person {
        person_home: String,
    },
    Unavailable {
        problem: String,
    },
    /// What the TypeScript threw rather than answered: an id no directory may be named after.
    Thrown {
        message: String,
    },
}

impl Choice {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Own {
                path,
                credential,
                credential_path,
            } => {
                json!({ "kind": "own", "path": path, "credential": credential, "credentialPath": credential_path })
            }
            Self::Person { person_home } => {
                json!({ "kind": "person", "reason": "keyring", "personHome": person_home })
            }
            Self::Unavailable { problem } => json!({ "kind": "unavailable", "problem": problem }),
            Self::Thrown { message } => json!({ "kind": "thrown", "message": message }),
        }
    }
}

/// `chooseCodexHome`: the home made ready under the first root that can carry it, the stale
/// ones under the others removed. Taken under `STEP`.
pub async fn choose(roots: &[String], agent: &str, item: Option<&str>, person: &Person) -> Choice {
    let _step = STEP.lock().await;
    choose_now(roots, agent, item, person)
}

fn choose_now(roots: &[String], agent: &str, item: Option<&str>, person: &Person) -> Choice {
    let person_home = person.codex_home();
    if sign_in_in_keyring(&person_home) {
        return Choice::Person { person_home };
    }
    let mut problems: Vec<String> = Vec::new();
    for root in roots {
        // `agentCodexHomePath` throws, before anything is made.
        if let Err(message) = home_path(root, agent, item) {
            return Choice::Thrown { message };
        }
        match prepare(root, agent, item, &person_home, &person.cwd) {
            Preparation::Failed {
                problem,
                developer_mode,
                clearing,
            } => {
                if developer_mode {
                    return Choice::Unavailable { problem };
                }
                if clearing {
                    problems.push(problem);
                    return Choice::Unavailable {
                        problem: problems.join(" "),
                    };
                }
                problems.push(problem);
            }
            Preparation::Ready {
                path,
                credential,
                credential_path,
            } => {
                for other in roots.iter().filter(|o| *o != root) {
                    let Ok(stale) = home_path(other, agent, item) else {
                        continue;
                    };
                    if in_use(&stale) {
                        continue;
                    }
                    if Path::new(&stale).exists()
                        && let Err(error) = remove_home(&stale)
                    {
                        eprintln!(
                            "[eo] could not remove the superseded Codex home {stale}: {error}"
                        );
                    }
                }
                return Choice::Own {
                    path,
                    credential,
                    credential_path,
                };
            }
        }
    }
    Choice::Unavailable {
        problem: problems.join(" "),
    }
}

/// `sideCallKeyringRefusal`.
pub fn side_call_keyring_refusal(person_home: &str) -> String {
    format!(
        "EO's memory calls on Codex — choosing which memory an agent is given, writing notes from its runs, and tidying them — run only in a Codex home of their own, and your Codex is set to keep its sign-in in your operating system's keyring (`keyring` or `auto`), which no other home can reach. Running them in your own Codex home would hand them your own MCP servers and settings, so this call was not made. To make these calls, set cli_auth_credentials_store = \"file\" in {} and sign in to Codex again.",
        code_span(&join(&[person_home, "config.toml"]))
    )
}

/// `sideCallCodexHome`.
pub async fn side_call_home(roots: &[String], person: &Person) -> Result<String, String> {
    match choose(roots, SIDE_CALL_HOME, None, person).await {
        Choice::Own { path, .. } => Ok(path),
        Choice::Person { person_home } => Err(side_call_keyring_refusal(&person_home)),
        Choice::Unavailable { problem } | Choice::Thrown { message: problem } => Err(problem),
    }
}

// ─── the sweep ───

fn readdir_or_none(path: &str) -> Result<Vec<String>, String> {
    match fs::read_dir(path) {
        Ok(entries) => Ok(entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()),
        Err(e) if missing(&e) => Ok(Vec::new()),
        Err(e) => Err(fs_message(&e, "scandir", path)),
    }
}

/// `removeCodexHomeAsync`, which only ever gets a home already renamed out of use.
async fn remove_home_async(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let Some(home) = lstat(&path) else {
            return Ok(());
        };
        if home.link || !home.directory {
            return unlink_if_present(&path);
        }
        let sessions_path = join(&[&path, SESSIONS_DIRECTORY]);
        let sessions = lstat(&sessions_path);
        if let Some(sessions) = sessions.filter(|s| !s.link) {
            return Err(real_sessions_problem(&sessions_path, sessions, &path));
        }
        if sessions.is_some() {
            unlink_if_present(&sessions_path)?;
        }
        let credential = join(&[&path, CREDENTIAL_FILE]);
        if lstat(&credential).is_some_and(|s| s.link || s.file) {
            unlink_if_present(&credential)?;
        }
        if lstat(&sessions_path).is_some() {
            return Err(format!("{sessions_path} could not be unlinked"));
        }
        rm_recursive(&path)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

fn unlink_if_present(path: &str) -> Result<(), String> {
    match unlink(path) {
        Err(error) if lstat(path).is_none() => {
            let _ = error;
            Ok(())
        }
        other => other,
    }
}

/// `removeCodexTreeAsync`: a directory of homes, each home removed as one is, and then it.
async fn remove_tree_async(path: String) -> Result<(), String> {
    let Some(stat) = lstat(&path) else {
        return Ok(());
    };
    if stat.link || !stat.directory || is_home_of_its_own(&path) {
        return remove_home_async(path).await;
    }
    for home in readdir_or_none(&path)? {
        remove_home_async(join(&[&path, &home])).await?;
    }
    let gone = path.clone();
    tokio::task::spawn_blocking(move || rm_recursive(&gone))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

#[derive(Clone, Copy)]
enum Remover {
    Home,
    Tree,
}

async fn remove_with(remover: Remover, path: String) -> Result<(), String> {
    match remover {
        Remover::Home => remove_home_async(path).await,
        Remover::Tree => remove_tree_async(path).await,
    }
}

/// `removeRetired`.
async fn remove_retired(retiring: &str, remover: Remover) -> Result<bool, String> {
    if !lock(&RETIRING).insert(retiring.to_string()) {
        return Ok(false);
    }
    let removed = remove_with(remover, retiring.to_string()).await;
    lock(&RETIRING).remove(retiring);
    removed.map(|()| true)
}

/// `dropCredentialThatIsNotALink`: what a kept home loses.
async fn keep_home(path: &str) {
    let Some(home) = lstat(path) else {
        return;
    };
    if !home.directory || home.link {
        return;
    }
    let credential = join(&[path, CREDENTIAL_FILE]);
    let seen = lstat(&credential);
    if seen.is_none_or(|s| s.link || !s.file) {
        return;
    }
    let _step = STEP.lock().await;
    if lstat(path).is_none_or(|now| now.link || !now.directory) {
        return;
    }
    if let Some(dropped) = drop_credential_not_link(&credential) {
        eprintln!("[eo] {dropped}");
    }
}

/// `refuseRealSessions`.
fn refuse_real_sessions(path: &str, directory_of_homes: bool) -> Result<(), String> {
    let mut homes = vec![path.to_string()];
    if directory_of_homes {
        homes.extend(
            readdir_or_none(path)?
                .into_iter()
                .map(|name| join(&[path, &name])),
        );
    }
    for home in homes {
        let Some(stat) = lstat(&home) else {
            continue;
        };
        if !stat.directory || stat.link {
            continue;
        }
        let sessions_path = join(&[&home, SESSIONS_DIRECTORY]);
        if let Some(sessions) = lstat(&sessions_path).filter(|s| !s.link) {
            return Err(real_sessions_problem(&sessions_path, sessions, &home));
        }
    }
    Ok(())
}

/// Whether a home is kept: Node's answer, from its database (`keep` in `sweepUnusedCodexHomes`).
pub type Keep<'a> =
    &'a (dyn Fn(String, Option<String>) -> futures::future::BoxFuture<'static, bool> + Send + Sync);

/// `claimAndRemove`: asked again whether it is kept, and renamed out of use, as one step under
/// `STEP`; then removed.
async fn claim_and_remove(
    parent: &str,
    name: &str,
    still_kept: impl std::future::Future<Output = bool>,
    remover: Remover,
) -> Result<bool, String> {
    let path = join(&[parent, name]);
    let retiring = join(&[parent, &retiring_name(name)]);
    {
        let _step = STEP.lock().await;
        if still_kept.await || in_use(&path) {
            return Ok(false);
        }
        match rename(&path, &retiring) {
            Ok(()) => {}
            Err(e) if missing(&e) => return Ok(false),
            Err(e) => return Err(fs_message(&e, "rename", &path)),
        }
    }
    remove_retired(&retiring, remover).await
}

/// `sweepCodexHomes`: every home under `root` no longer used removed; what was removed, by its
/// path under `root`.
pub async fn sweep(root: &str, keep: Keep<'_>) -> Vec<String> {
    let names = match readdir_or_none(root) {
        Ok(names) => names,
        Err(error) => {
            eprintln!("[eo] could not remove the unused Codex home {root}: {error}");
            return Vec::new();
        }
    };
    let mut removed = Vec::new();
    for name in names {
        let path = join(&[root, &name]);
        if lock(&RETIRING).contains(&path) {
            continue;
        }
        let outcome: Result<(), String> = async {
            if name.starts_with(RETIRING_PREFIX) {
                if remove_retired(&path, Remover::Tree).await? {
                    removed.push(name.clone());
                }
                return Ok(());
            }
            if name == SIDE_CALL_HOME {
                keep_home(&path).await;
                return Ok(());
            }
            let Some(directory) = lstat(&path) else {
                return Ok(());
            };
            let real = directory.directory && !directory.link;
            if !real || !keep(name.clone(), None).await {
                if real {
                    refuse_real_sessions(&path, true)?;
                }
                let asked = async { real && keep(name.clone(), None).await };
                if claim_and_remove(root, &name, asked, Remover::Tree).await? {
                    removed.push(name.clone());
                }
                return Ok(());
            }
            if is_home_of_its_own(&path) {
                refuse_real_sessions(&path, false)?;
                let still = async { !is_home_of_its_own(&path) };
                if claim_and_remove(root, &name, still, Remover::Home).await? {
                    removed.push(name.clone());
                }
                return Ok(());
            }
            for home in readdir_or_none(&path)? {
                let home_path = join(&[&path, &home]);
                if lock(&RETIRING).contains(&home_path) {
                    continue;
                }
                let one: Result<(), String> = async {
                    if home.starts_with(RETIRING_PREFIX) {
                        if remove_retired(&home_path, Remover::Home).await? {
                            removed.push(join(&[&name, &home]));
                        }
                        return Ok(());
                    }
                    let item = (home != AGENT_HOME).then(|| home.clone());
                    if keep(name.clone(), item.clone()).await || in_use(&home_path) {
                        keep_home(&home_path).await;
                        return Ok(());
                    }
                    refuse_real_sessions(&home_path, false)?;
                    let asked = keep(name.clone(), item);
                    if claim_and_remove(&path, &home, asked, Remover::Home).await? {
                        removed.push(join(&[&name, &home]));
                    }
                    Ok(())
                }
                .await;
                if let Err(error) = one {
                    eprintln!("[eo] could not remove the unused Codex home {home_path}: {error}");
                }
            }
            Ok(())
        }
        .await;
        if let Err(error) = outcome {
            eprintln!("[eo] could not remove the unused Codex home {path}: {error}");
        }
    }
    removed
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn scratch(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("eo-codex-home-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn prepares_a_home_and_sweeps_it_once_unkept() {
        let base = scratch("sweep");
        let person = join(&[&base, "person"]);
        fs::create_dir_all(&person).unwrap();
        fs::write(join(&[&person, "auth.json"]), "{}").unwrap();
        let root = join(&[&base, "homes"]);
        let who = Person {
            codex_home: Some(person.clone()),
            home: base.clone(),
            cwd: base.clone(),
        };
        let Choice::Own {
            path, credential, ..
        } = choose(std::slice::from_ref(&root), "agent-1", Some("item-1"), &who).await
        else {
            panic!("no home");
        };
        assert_eq!(credential, "carried");
        assert!(lstat(&join(&[&path, "sessions"])).unwrap().link);
        fs::write(join(&[&path, "config.toml"]), "x").unwrap();
        // Held: not scrubbed, not swept.
        let held = hold(&path);
        let _ = choose(std::slice::from_ref(&root), "agent-1", Some("item-1"), &who).await;
        assert!(Path::new(&join(&[&path, "config.toml"])).exists());
        let kept: Arc<
            dyn Fn(String, Option<String>) -> futures::future::BoxFuture<'static, bool>
                + Send
                + Sync,
        > = Arc::new(|_, item| Box::pin(async move { item.is_none() }));
        assert!(sweep(&root, kept.as_ref()).await.is_empty());
        drop(held);
        assert_eq!(
            sweep(&root, kept.as_ref()).await,
            vec!["agent-1/item-1".to_string()]
        );
        assert!(lstat(&path).is_none());
        assert!(lstat(&join(&[&person, "auth.json"])).is_some());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn reads_where_the_sign_in_is_kept() {
        assert_eq!(
            credential_store(Some("cli_auth_credentials_store = \"keyring\"\n[x]\n")),
            "keyring"
        );
        assert_eq!(
            credential_store(Some("[x]\ncli_auth_credentials_store = 'auto'")),
            "file"
        );
        assert_eq!(credential_store(None), "file");
    }
}

#[cfg(all(test, unix))]
mod sweep_agents {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn sweeps_an_agent_nobody_keeps() {
        let base = std::env::temp_dir().join(format!("eo-sweep-dbg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let base = base.to_string_lossy().into_owned();
        let person = join(&[&base, "person"]);
        fs::create_dir_all(&person).unwrap();
        fs::write(join(&[&person, "auth.json"]), "{}").unwrap();
        let root = join(&[&base, "homes"]);
        let who = Person {
            codex_home: Some(person.clone()),
            home: base.clone(),
            cwd: base.clone(),
        };
        let _ = choose(std::slice::from_ref(&root), "deleted", Some("any"), &who).await;
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        let kept: Arc<
            dyn Fn(String, Option<String>) -> futures::future::BoxFuture<'static, bool>
                + Send
                + Sync,
        > = Arc::new(move |a, i| {
            lock(&seen).push((a, i));
            Box::pin(async { false })
        });
        let removed = sweep(&root, kept.as_ref()).await;
        assert_eq!(
            lock(&asked).len(),
            2,
            "asked before the claim and again in it"
        );
        assert_eq!(removed, vec!["deleted".to_string()]);
        let _ = fs::remove_dir_all(&base);
    }
}
