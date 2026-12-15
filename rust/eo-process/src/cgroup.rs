//! A cgroup of an agent's own, below EO's (EO-494): `cgroupContainment.ts`, ported.
//!
//! The one record of "started by this agent" that nothing the agent does can lose. A process's
//! cgroup is inherited across fork and exec, is not touched by `setsid`, by re-parenting or by
//! any environment, and can only be changed by a deliberate write to a cgroup EO's user may
//! write to — so every process in the agent's cgroup is the agent's, and the agent's cgroup holds
//! every process the agent started.
//!
//! Linux with cgroup v2, where EO's own cgroup is its user's to write to. Anywhere else — macOS,
//! Windows, a cgroup EO's user does not own, cgroup v1 — [`contain`] answers `None` and the tree
//! falls back to finding descendants ([`crate::tree`]), which is said once, to the log, in the
//! TypeScript's words.
//!
//! The agent is in its cgroup before it runs a single instruction of its own
//! ([`contained_launch`]): what is spawned is `/bin/sh`, which writes its own pid into the cgroup
//! and then `exec`s the agent in its place. Moving the process in after the spawn is only the
//! second line, for a spawn that could not go through the shell.
//!
//! The same paths, names and fallbacks as `rust/eo-mcp-supervisor`'s `posix.rs`, which contains
//! one supervised server the same way under `eo-server-<mark>`.

use crate::platform::Platform;
use crate::warn::warn;
use crate::{Env, posix_join};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

const ROOT: &str = "/sys/fs/cgroup";

/// Why [`contain`] will not work here, once one attempt has said so; `None` until then.
static UNAVAILABLE: Mutex<Option<String>> = Mutex::new(None);

fn unavailable() -> Option<String> {
    UNAVAILABLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// EO's own cgroup directory, on cgroup v2; `None` where there is none.
pub fn own_cgroup_directory() -> Option<String> {
    if Platform::current() != Platform::Linux {
        return None;
    }
    if !Path::new(&posix_join(&[ROOT, "cgroup.controllers"])).exists() {
        return None; // Not the unified hierarchy.
    }
    let text = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let line = text.split('\n').find(|entry| entry.starts_with("0::"))?;
    let relative = crate::table::js_trim(line.get(3..).unwrap_or_default());
    Some(posix_join(&[ROOT, relative]))
}

/// A cgroup a tree is held in: what it holds, and the kernel's kill.
#[derive(Clone, Debug)]
pub struct Containment {
    path: String,
    /// Whether EO takes it away once it is empty: its own, yes; a systemd scope's, which systemd
    /// removes, no.
    removable: bool,
}

impl Containment {
    /// The cgroup's directory.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Every process in it and in any cgroup below it — what the agent has made of it.
    pub fn pids(&self) -> Vec<i64> {
        let mut pids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for directory in walk(&self.path) {
            for pid in read_pids(&directory) {
                if seen.insert(pid) {
                    pids.push(pid);
                }
            }
        }
        pids
    }

    /// SIGKILL to every process in it, by the kernel (`cgroup.kill`, Linux 5.14): nothing in it
    /// can fork its way out of the kill. False where the kernel is older and every pid has to be
    /// signalled instead.
    pub fn kill(&self) -> bool {
        let file = posix_join(&[&self.path, "cgroup.kill"]);
        if !Path::new(&file).exists() {
            return false;
        }
        std::fs::write(&file, "1").is_ok()
    }

    /// Takes the cgroup away once it is empty. Whether it is gone.
    pub fn remove(&self) -> bool {
        if self.removable {
            // Deepest first: a cgroup with cgroups below it cannot go.
            for directory in walk(&self.path).into_iter().rev() {
                // Not empty yet, or already gone.
                let _ = std::fs::remove_dir(directory);
            }
        }
        !Path::new(&self.path).exists()
    }
}

/// `containment(path)`: a cgroup EO made, and takes away.
pub fn containment(path: &str) -> Containment {
    Containment {
        path: path.to_string(),
        removable: true,
    }
}

/// A systemd scope's cgroup (EO-738): never taken away by EO — systemd removes it once the last
/// process has gone.
pub(crate) fn scope_containment(path: &str) -> Containment {
    Containment {
        path: path.to_string(),
        removable: false,
    }
}

/// Says once, to the log, that this machine gets the best-effort side of EO-494's named
/// exception, and why; every later spawn is planned without containment.
fn give_up(reason: &str) {
    let mut unavailable = UNAVAILABLE.lock().unwrap_or_else(PoisonError::into_inner);
    if unavailable.is_some() {
        return;
    }
    *unavailable = Some(reason.to_string());
    drop(unavailable);
    warn(&format!(
        "[eo] agent processes are not contained in a cgroup of their own: {reason}. What an agent starts is found by its parentage and its environment instead, which cannot promise a process that both replaces its environment and is orphaned before EO looks."
    ));
}

/// Moves `pid` into a new cgroup named `name` below EO's own, and answers it; `None` where that
/// cannot be done here, said once to the log.
pub fn contain(pid: u32, name: &str) -> Option<Containment> {
    if unavailable().is_some() {
        return None;
    }
    let Some(parent) = own_cgroup_directory() else {
        give_up("no cgroup v2 hierarchy");
        return None;
    };
    let path = posix_join(&[&parent, name]);
    if let Err(error) = std::fs::create_dir(&path) {
        give_up(&format!(
            "cannot create a cgroup under {parent} ({})",
            crate::sys::error_code(&error)
        ));
        return None;
    }
    if let Err(error) = std::fs::write(posix_join(&[&path, "cgroup.procs"]), pid.to_string()) {
        // Left empty where it will not go; harmless, and gone with EO's own cgroup.
        let _ = std::fs::remove_dir(&path);
        // A process already gone is this one's problem, not the machine's.
        if error.raw_os_error() != Some(ESRCH) {
            give_up(&format!(
                "cannot move a process into {path} ({})",
                crate::sys::error_code(&error)
            ));
        }
        return None;
    }
    Some(containment(&path))
}

const ESRCH: i32 = 3;

type Adopt = Box<dyn FnOnce(Option<u32>) -> Option<Containment> + Send>;

/// How a tree's root is to be spawned so that it starts inside its cgroup, and what to do once
/// it has been.
pub struct ContainedLaunch {
    /// What to spawn in place of the root's own command — `/bin/sh`, where it can be contained.
    pub command: OsString,
    pub args: Vec<OsString>,
    adopt: Option<Adopt>,
}

impl ContainedLaunch {
    pub(crate) fn new(command: OsString, args: Vec<OsString>, adopt: Adopt) -> Self {
        Self {
            command,
            args,
            adopt: Some(adopt),
        }
    }

    /// The command unchanged, contained nowhere.
    pub(crate) fn unchanged(command: &OsStr, args: &[OsString]) -> Self {
        Self::new(command.to_os_string(), args.to_vec(), Box::new(|_| None))
    }

    /// Called with the spawned pid at once — `None` for a spawn that failed: moves it in a
    /// second time — harmless when the shell already has, and the whole of it for a spawn that
    /// did not go through the shell — and answers the cgroup, or `None`. Once; a second call
    /// answers `None`.
    pub fn adopt(&mut self, pid: Option<u32>) -> Option<Containment> {
        self.adopt.take().and_then(|adopt| adopt(pid))
    }
}

/// The shell that puts itself in the cgroup named by `$0` and becomes the root. A write that
/// fails is not a reason to withhold the root: it starts all the same, and `adopt` tries once
/// more from outside.
pub const TRAMPOLINE: &str = "echo $$ > \"$0/cgroup.procs\" 2>/dev/null; exec \"$@\"";

/// Plans `command args` so it starts inside a new cgroup named `name` (EO-494):
/// `/bin/sh -c TRAMPOLINE <cgroup> command args…`.
///
/// Only for a command that is there to be run. One that is not is spawned as it is, so the
/// caller sees the spawn's own `ENOENT` — how a backend that is not installed is told apart —
/// rather than a shell's "not found" and exit 127. Where nothing can be contained, the plan is
/// the command unchanged and `adopt` answers `None`.
pub fn contained_launch(
    name: &str,
    command: &OsStr,
    args: &[OsString],
    env: Option<&Env>,
    cwd: Option<&Path>,
) -> ContainedLaunch {
    let platform = Platform::current();
    if platform != Platform::Linux {
        give_up(&format!("{platform} has no cgroups"));
    }
    if unavailable().is_some() {
        return ContainedLaunch::unchanged(command, args);
    }
    let Some(parent) = own_cgroup_directory() else {
        give_up("no cgroup v2 hierarchy");
        return ContainedLaunch::unchanged(command, args);
    };
    let path = posix_join(&[&parent, name]);
    if let Err(error) = std::fs::create_dir(&path) {
        give_up(&format!(
            "cannot create a cgroup under {parent} ({})",
            crate::sys::error_code(&error)
        ));
        return ContainedLaunch::unchanged(command, args);
    }
    let search = env
        .and_then(|env| env.get(OsStr::new("PATH")).cloned())
        .or_else(|| std::env::var_os("PATH"));
    let runnable = executable(command, search.as_deref(), cwd)
        && executable(OsStr::new("/bin/sh"), None, None);
    let (spawned, spawned_args) = if runnable {
        let mut shell_args = vec![
            OsString::from("-c"),
            OsString::from(TRAMPOLINE),
            OsString::from(&path),
            command.to_os_string(),
        ];
        shell_args.extend(args.iter().cloned());
        (OsString::from("/bin/sh"), shell_args)
    } else {
        (command.to_os_string(), args.to_vec())
    };
    ContainedLaunch::new(
        spawned,
        spawned_args,
        Box::new(move |pid| {
            let Some(pid) = pid else {
                // Never started; nothing will be in it.
                let _ = std::fs::remove_dir(&path);
                return None;
            };
            if let Err(error) =
                std::fs::write(posix_join(&[&path, "cgroup.procs"]), pid.to_string())
            {
                // Gone already is the process's business. Anything else, and the shell —
                // writing as the same user — was refused too.
                if error.raw_os_error() != Some(ESRCH) {
                    let _ = std::fs::remove_dir(&path);
                    give_up(&format!(
                        "cannot move a process into {path} ({})",
                        crate::sys::error_code(&error)
                    ));
                    return None;
                }
            }
            Some(containment(&path))
        }),
    )
}

/// Whether `command` names a file that can be run, as `spawn` would look it up: by its path
/// where it has a `/` in it, along `path` where it does not.
pub fn executable(command: &OsStr, path: Option<&OsStr>, cwd: Option<&Path>) -> bool {
    let text = command.to_string_lossy();
    let candidates: Vec<PathBuf> = if text.contains('/') {
        if Path::new(command).is_absolute() || text.starts_with('/') {
            vec![PathBuf::from(command)]
        } else {
            let base = cwd
                .map(Path::to_path_buf)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_default();
            vec![PathBuf::from(posix_join(&[&base.to_string_lossy(), &text]))]
        }
    } else {
        let delimiter = if cfg!(windows) { ';' } else { ':' };
        path.map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
            .split(delimiter)
            .filter(|directory| !directory.is_empty())
            .map(|directory| Path::new(directory).join(command))
            .collect()
    };
    candidates
        .iter()
        .any(|candidate| crate::sys::executable(candidate))
}

/// Whether [`contain`] can work here: cgroup v2, a cgroup EO can make below its own, and EO's own
/// `cgroup.procs` its to write — which moving a process out of it into one below needs. Asked
/// without moving anything.
pub fn containment_available() -> bool {
    if unavailable().is_some() {
        return false;
    }
    let Some(parent) = own_cgroup_directory() else {
        return false;
    };
    let probe = posix_join(&[&parent, &format!("eo-probe-{}", std::process::id())]);
    let available = crate::sys::writable(Path::new(&posix_join(&[&parent, "cgroup.procs"])))
        && std::fs::create_dir(&probe).is_ok()
        && crate::sys::writable(Path::new(&posix_join(&[&probe, "cgroup.procs"])));
    // Never made, where it was not.
    let _ = std::fs::remove_dir(&probe);
    available
}

/// `path` and every cgroup below it, parents first.
fn walk(path: &str) -> Vec<String> {
    let mut found = vec![path.to_string()];
    let mut index = 0;
    while index < found.len() {
        // Gone while being read, and then there is nothing below it.
        if let Ok(entries) = std::fs::read_dir(&found[index]) {
            let mut names: Vec<String> = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            let parent = found[index].clone();
            found.extend(names.iter().map(|name| posix_join(&[&parent, name])));
        }
        index += 1;
    }
    found
}

fn read_pids(directory: &str) -> Vec<i64> {
    std::fs::read_to_string(posix_join(&[directory, "cgroup.procs"]))
        .map(|text| {
            text.split('\n')
                .filter(|line| !line.is_empty())
                .map(|line| line.parse().unwrap_or(crate::table::NOT_A_PID))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_command_as_spawn_would() {
        #[cfg(unix)]
        {
            assert!(executable(OsStr::new("/bin/sh"), None, None));
            assert!(executable(
                OsStr::new("sh"),
                Some(OsStr::new("/nowhere::/bin")),
                None
            ));
            assert!(!executable(
                OsStr::new("sh"),
                Some(OsStr::new("/nowhere")),
                None
            ));
            assert!(executable(
                OsStr::new("../bin/sh"),
                None,
                Some(Path::new("/usr"))
            ));
        }
        assert!(!executable(OsStr::new("/nowhere/agent"), None, None));
    }

    #[test]
    fn plans_an_absent_command_unchanged() {
        let mut launch = contained_launch(
            "eo-tree-absent",
            OsStr::new("/nowhere/agent"),
            &[OsString::from("--go")],
            None,
            None,
        );
        assert_eq!(launch.command, OsString::from("/nowhere/agent"));
        assert_eq!(launch.args, vec![OsString::from("--go")]);
        assert!(launch.adopt(None).is_none());
    }
}
