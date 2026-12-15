//! Linux and macOS: the server is spawned here, its stdout and stderr inherited and its stdin
//! relayed, and its tree — contained in a cgroup of its own where Linux allows one, found by
//! parentage and the mark everywhere else — ended when the backend goes. The POSIX half of
//! `superviseStdioServer.mjs`, function for function.

use crate::tree::{self, Known, Table};
use crate::{EXIT_POLL_MS, MARK_VARIABLE, POLL_MS, js, new_mark, relay, write_stderr};
use std::collections::HashSet;
use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a child gets to end on its own terms before it is ended for it.
const GRACE_MS: u64 = 2000;

/// How long to wait for a killed child to actually be collected. Generous, because too short
/// leaves a zombie behind, which is the whole thing this exists to prevent.
const REAP_BUDGET_MS: u64 = 5000;

/// How often the server's descendants are looked for while it runs, where its tree is not
/// contained (EO-494), so one whose parent has gone by the time this ends is still known.
const TREE_POLL_MS: u64 = 2000;

/// Between looks while the server's tree is being ended.
const SWEEP_MS: u64 = 50;

/// macOS's `ps`, by its path: the backend chose this process's PATH, and a PATH without `/bin`
/// left the server's tree unfound (EO-640).
const DARWIN_PS: &str = "/bin/ps";

/// The shell that puts itself in the cgroup named by `$0` and becomes the server, so the server
/// is inside before it runs an instruction of its own. A failed write does not withhold the
/// server; `adopt` tries again from outside.
const TRAMPOLINE: &str = "echo $$ > \"$0/cgroup.procs\" 2>/dev/null; exec \"$@\"";

/// The two system calls std does not offer: signalling a pid it did not spawn, and asking
/// whether a path can be executed as `spawn` would look it up.
mod sys {
    use std::ffi::CStr;
    use std::os::raw::{c_char, c_int};

    // SAFETY: kill(2) and access(2) as POSIX declares them; `pid_t` is `i32` on Linux and macOS.
    unsafe extern "C" {
        /// Integers in and out: nothing of this process's memory is read or written.
        safe fn kill(pid: i32, sig: c_int) -> c_int;
        fn access(path: *const c_char, mode: c_int) -> c_int;
    }

    pub const SIGTERM: c_int = 15;
    pub const SIGKILL: c_int = 9;
    const X_OK: c_int = 1;
    const ESRCH: i32 = 3;

    /// `process.kill(pid, sig)`.
    pub fn signal(pid: i64, sig: c_int) -> std::io::Result<()> {
        let Ok(pid) = i32::try_from(pid) else {
            return Err(std::io::Error::from_raw_os_error(ESRCH));
        };
        if kill(pid, sig) == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// `accessSync(path, constants.X_OK)` succeeding.
    pub fn executable(path: &CStr) -> bool {
        // SAFETY: `path` is NUL-terminated and outlives the call, which is all access(2) reads.
        unsafe { access(path.as_ptr(), X_OK) == 0 }
    }
}

const EPERM: i32 = 1;
const ESRCH: i32 = 3;
#[cfg(target_os = "linux")]
const ENOEXEC: i32 = 8;

fn os(bytes: Vec<u8>) -> OsString {
    OsString::from_vec(bytes)
}

/// cgroup v2 directory of this process, or none.
fn own_cgroup() -> Option<Vec<u8>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if !Path::new("/sys/fs/cgroup/cgroup.controllers").exists() {
        return None;
    }
    let text = std::fs::read("/proc/self/cgroup").ok()?;
    let line = text
        .split(|byte| *byte == b'\n')
        .find(|entry| entry.starts_with(b"0::"))?;
    Some(js::posix_join(&[b"/sys/fs/cgroup", line[3..].trim_ascii()]))
}

/// Where `command` is, as `spawn` would look it up: the first candidate that can be run.
fn resolve(command: &[u8]) -> Option<Vec<u8>> {
    let candidates: Vec<Vec<u8>> = if command.contains(&b'/') {
        if command.first() == Some(&b'/') {
            vec![command.to_vec()]
        } else {
            let cwd = std::env::current_dir()
                .map(|directory| directory.into_os_string().into_vec())
                .unwrap_or_default();
            vec![js::posix_join(&[&cwd, command])]
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        path.as_bytes()
            .split(|byte| *byte == b':')
            .filter(|directory| !directory.is_empty())
            .map(|directory| js::posix_join(&[directory, command]))
            .collect()
    };
    candidates.into_iter().find(|candidate| {
        CString::new(candidate.as_slice()).is_ok_and(|path| sys::executable(&path))
    })
}

/// Whether `command` names a file that can be run, as `spawn` would look it up.
fn runnable(command: &[u8]) -> bool {
    resolve(command).is_some()
}

/// How to spawn the server.
struct Launch {
    command: OsString,
    args: Vec<OsString>,
    /// The server's cgroup, where there is one to be had.
    path: Option<PathBuf>,
}

/// How to spawn the server so it starts inside a cgroup of its own below this process's:
/// `/bin/sh -c TRAMPOLINE <cgroup> command args…`. A command that is not there is spawned as it
/// is, so its failure is the `ENOENT` reported below rather than a shell's exit 127.
fn contained_launch(command: &OsStr, args: &[OsString], mark: &str) -> Launch {
    let unchanged = || Launch {
        command: command.to_os_string(),
        args: args.to_vec(),
        path: None,
    };
    // `EO_SUPERVISOR_CONTAIN=0` is for the file's tests of the other way, on a machine where
    // containment works.
    if std::env::var_os("EO_SUPERVISOR_CONTAIN").is_some_and(|value| value == "0") {
        return unchanged();
    }
    let Some(parent) = own_cgroup() else {
        return unchanged();
    };
    let path = PathBuf::from(os(js::posix_join(&[
        &parent,
        format!("eo-server-{mark}").as_bytes(),
    ])));
    if std::fs::create_dir(&path).is_err() {
        return unchanged();
    }
    if !runnable(command.as_bytes()) || !runnable(b"/bin/sh") {
        return Launch {
            path: Some(path),
            ..unchanged()
        };
    }
    let mut shell_args = vec![
        OsString::from("-c"),
        OsString::from(TRAMPOLINE),
        path.clone().into_os_string(),
        command.to_os_string(),
    ];
    shell_args.extend(args.iter().cloned());
    Launch {
        command: OsString::from("/bin/sh"),
        args: shell_args,
        path: Some(path),
    }
}

/// Moves the spawned server in from outside as well — the whole of it where the shell was not
/// used — and answers the cgroup, or none.
fn adopt(path: Option<PathBuf>, pid: Option<u32>) -> Option<PathBuf> {
    let path = path?;
    let Some(pid) = pid else {
        remove_cgroup(&path);
        return None;
    };
    if let Err(error) = std::fs::write(path.join("cgroup.procs"), pid.to_string()) {
        // Gone already is the server's business; anything else, and the shell — the same
        // user — was refused too.
        if error.raw_os_error() != Some(ESRCH) {
            remove_cgroup(&path);
            return None;
        }
    }
    Some(path)
}

/// A directory's entries as `readdirSync` lists them: sorted by name, as libuv's scandir sorts.
fn sorted_entries(directory: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    let mut entries = std::fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by(|one, two| one.file_name().as_bytes().cmp(two.file_name().as_bytes()));
    Ok(entries)
}

/// `path` and every cgroup below it, parents first.
fn cgroups(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![path.to_path_buf()];
    let mut index = 0;
    while index < found.len() {
        // Gone while being read, and then there is nothing below it.
        if let Ok(entries) = sorted_entries(&found[index]) {
            for entry in entries {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    found.push(found[index].join(entry.file_name()));
                }
            }
        }
        index += 1;
    }
    found
}

fn remove_cgroup(path: &Path) {
    for directory in cgroups(path).into_iter().rev() {
        // Not empty, or gone.
        let _ = std::fs::remove_dir(directory);
    }
}

/// Is there still a process behind this id? `EPERM` counts as yes: it means the process exists
/// and this one may not signal it, which is the answer a re-parented child gets when it asks
/// about pid 1. Reading that as "gone" would make every supervised server shut itself down a
/// moment after starting.
fn alive(pid: i64) -> bool {
    match sys::signal(pid, 0) {
        Ok(()) => true,
        Err(error) => error.raw_os_error() == Some(EPERM),
    }
}

/// What the stdin relay says when it stops: the backend's end of the pipe closed or failed. On
/// a failure the server's stdin is handed back to be kept open, as Node keeps it.
enum Input {
    Ended(Option<ChildStdin>),
}

/// The relay's ending, as the file's pipe has it: at EOF the server's stdin is closed (`end:
/// true`), then `end` is asked for; on a failure, `end` is asked for with it left open.
fn relay(server: ChildStdin, events: &mpsc::Sender<Input>) {
    relay::relay(server, |ended| {
        let kept = match ended {
            relay::Ended::Eof(_) => None,
            relay::Ended::Failed(kept) => kept,
        };
        let _ = events.send(Input::Ended(kept));
    });
}

struct Supervisor {
    child: Child,
    pid: i64,
    own: i64,
    /// Whether the child is gone: its exit collected, or no longer this process's to collect.
    gone: bool,
    /// What the child exited with, once it has: its code, or none for a signal.
    code: Option<i32>,
    cgroup: Option<PathBuf>,
    /// `${MARK_VARIABLE}=${mark}`.
    needle: String,
    known: Known,
}

impl Supervisor {
    fn exited(&mut self) -> bool {
        if !self.gone {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.gone = true;
                    self.code = status.code();
                }
                Ok(None) => {}
                Err(_) => self.gone = true,
            }
        }
        self.gone
    }

    /// The process table: pid → row, or none where it cannot be read. `marked` is asked for only
    /// when it is needed.
    fn process_table(&self, with_mark: bool) -> Option<Table> {
        let mut table = Table::default();
        if cfg!(target_os = "linux") {
            for entry in sorted_entries(Path::new("/proc")).ok()? {
                let name = entry.file_name();
                let name = name.as_bytes();
                if name.is_empty() || !name.iter().all(u8::is_ascii_digit) {
                    continue;
                }
                let directory = entry.path();
                // Gone between the listing and the read.
                let Ok(stat) = std::fs::read(directory.join("stat")) else {
                    continue;
                };
                // Not ours to read, and then not marked.
                let marked = with_mark
                    && std::fs::read(directory.join("environ"))
                        .is_ok_and(|environ| tree::environ_holds(&environ, self.needle.as_bytes()));
                let pid = std::str::from_utf8(name)
                    .ok()
                    .and_then(|digits| digits.parse().ok())
                    .unwrap_or(tree::NOT_A_PID);
                table.insert(pid, tree::linux_row(&stat, marked));
            }
            return Some(table);
        }
        if cfg!(target_os = "macos") {
            let listing = ps(&["-A", "-o", "pid=,ppid=,stat=,lstart="])?;
            for line in listing.split('\n') {
                if let Some((pid, row)) = tree::darwin_row(line) {
                    table.insert(pid, row);
                }
            }
            if with_mark {
                let environments = ps(&["-A", "-wwE", "-o", "pid=,command="])?;
                for line in environments.split('\n') {
                    if let Some(row) = tree::darwin_pid(line).and_then(|pid| table.get_mut(pid))
                        && tree::darwin_line_holds(line, &self.needle)
                    {
                        row.marked = true;
                    }
                }
            }
            return Some(table);
        }
        None
    }

    /// Every process in the server's cgroup and below it.
    fn contained_pids(&self) -> Vec<i64> {
        let Some(cgroup) = &self.cgroup else {
            return Vec::new();
        };
        let mut pids = Vec::new();
        let mut seen = HashSet::new();
        for directory in cgroups(cgroup) {
            // Gone while being read.
            let Ok(text) = std::fs::read_to_string(directory.join("cgroup.procs")) else {
                continue;
            };
            for pid in text.split('\n').filter(|line| !line.is_empty()) {
                let pid = pid.parse().unwrap_or(tree::NOT_A_PID);
                if seen.insert(pid) {
                    pids.push(pid);
                }
            }
        }
        pids
    }

    /// SIGKILL to everything in the server's cgroup, by the kernel, where it can (Linux 5.14).
    fn kill_contained(&self) {
        if let Some(cgroup) = &self.cgroup {
            // An older kernel: every pid is signalled instead.
            let _ = std::fs::write(cgroup.join("cgroup.kill"), "1");
        }
    }

    /// The server's tree now, the server itself left out (`tree::descendants`).
    fn descendants(&mut self, with_mark: bool) -> Vec<i64> {
        let table = self.process_table(with_mark);
        let contained = self.contained_pids();
        let running = !self.exited();
        tree::descendants(
            table.as_ref(),
            &contained,
            self.pid,
            running,
            self.own,
            &mut self.known,
        )
    }

    /// `descendants()`: with the mark where there is no cgroup.
    fn tree_now(&mut self) -> Vec<i64> {
        let with_mark = self.cgroup.is_none();
        self.descendants(with_mark)
    }

    /// `child.kill(signal)`: nothing once the child has exited, so a collected pid is never
    /// signalled.
    fn signal_child(&mut self, sig: i32) {
        if self.exited() {
            return;
        }
        if sig == sys::SIGKILL {
            let _ = self.child.kill();
        } else {
            let _ = sys::signal(self.pid, sig);
        }
    }

    /// End the server and everything it started, then this process. Graceful first, then not;
    /// and only once the child is really collected and nothing it started is still there.
    fn end(&mut self, code: i32) -> ! {
        self.end_tree();
        if let Some(cgroup) = self.cgroup.clone() {
            remove_cgroup(&cgroup);
        }
        std::process::exit(code);
    }

    /// `endOnPosix`, then SIGKILL to whatever is still found, until the tree is gone or the
    /// budget is spent.
    fn end_tree(&mut self) {
        let began = Instant::now();
        self.end_gracefully();
        loop {
            let left = self.tree_now();
            if self.exited() && left.is_empty() {
                break;
            }
            // Signalled before the budget is consulted: what a look found must be ended, not
            // only named.
            self.signal_child(sys::SIGKILL);
            self.kill_contained();
            for &pid in &left {
                let _ = sys::signal(pid, sys::SIGKILL);
            }
            if began.elapsed() >= Duration::from_millis(GRACE_MS + REAP_BUDGET_MS) {
                let mut named = Vec::new();
                if !self.exited() {
                    named.push(self.pid);
                }
                named.extend(left);
                let named: Vec<String> = named.iter().map(i64::to_string).collect();
                write_stderr(&format!(
                    "eo: the supervised server's tree did not end: {}\n",
                    named.join(", ")
                ));
                break;
            }
            std::thread::sleep(Duration::from_millis(SWEEP_MS));
        }
    }

    /// SIGTERM to the whole tree, the grace, then SIGKILL to what is left.
    fn end_gracefully(&mut self) {
        let began = Instant::now();
        let mut termed = HashSet::new();
        let mut term = |supervisor: &mut Self| {
            for pid in supervisor.tree_now() {
                if termed.insert(pid) {
                    let _ = sys::signal(pid, sys::SIGTERM);
                }
            }
        };
        term(self);
        self.signal_child(sys::SIGTERM);
        // A server that goes quietly, with all it started, does not have to wait out the grace.
        while began.elapsed() < Duration::from_millis(GRACE_MS) {
            term(self);
            if self.exited() && self.tree_now().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(SWEEP_MS));
        }
        self.kill_contained();
        self.signal_child(sys::SIGKILL);
        for pid in self.tree_now() {
            let _ = sys::signal(pid, sys::SIGKILL);
        }
    }
}

/// `execFileSync("/bin/ps", args)`: its output, or none where it failed. Its stderr is this
/// process's, as `execFileSync` writes a child's stderr through.
fn ps(args: &[&str]) -> Option<String> {
    let output = Command::new(DARWIN_PS)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The server, spawned as Node's `spawn` would: stdin a pipe, stdout and stderr this process's,
/// and the environment this process was given with the mark on top. A script without a `#!`
/// line is run by `/bin/sh`, as libuv's exec runs it on Linux.
fn spawn(launch: &Launch, mark: &str) -> std::io::Result<Child> {
    let start = |command: &OsStr, args: &[OsString]| {
        Command::new(command)
            .args(args)
            .env(MARK_VARIABLE, mark)
            .stdin(Stdio::piped())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
    };
    match start(&launch.command, &launch.args) {
        #[cfg(target_os = "linux")]
        Err(error) if error.raw_os_error() == Some(ENOEXEC) => {
            // The script as exec found it: the command itself where it names a path, its first
            // runnable match on PATH where it does not.
            let script = if launch.command.as_bytes().contains(&b'/') {
                launch.command.clone()
            } else {
                match resolve(launch.command.as_bytes()) {
                    Some(found) => os(found),
                    None => return Err(error),
                }
            };
            let mut args = vec![script];
            args.extend(launch.args.iter().cloned());
            start(OsStr::new("/bin/sh"), &args)
        }
        spawned => spawned,
    }
}

/// `EO_SUPERVISOR_ADOPT_DELAY_MS`, for the file's tests: it holds back the move from outside,
/// which is what shows the server was inside its cgroup without it.
fn adopt_delay() {
    let delay = js::number(
        &std::env::var("EO_SUPERVISOR_ADOPT_DELAY_MS").unwrap_or_else(|_| "0".to_string()),
    );
    if delay > 0.0 {
        if delay.is_finite() {
            std::thread::sleep(Duration::from_secs_f64(delay / 1000.0));
        } else {
            loop {
                std::thread::park();
            }
        }
    }
}

/// Runs the server until the backend goes or the server does, then ends its tree and exits.
pub fn supervise(command: &OsStr, args: &[OsString], started_by: i64) -> ! {
    let mark = new_mark();
    let launch = contained_launch(command, args, &mark);
    if launch.command.is_empty() {
        js::empty_command();
    }
    let spawned = spawn(&launch, &mark);
    if let Err(error) = &spawned
        && js::thrown_by_spawn(error)
    {
        // Node throws this one where it stands, before anything after `spawn` runs.
        js::spawn_failure(&launch.command, error);
    }
    adopt_delay();
    let cgroup = adopt(launch.path.clone(), spawned.as_ref().ok().map(Child::id));
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => js::spawn_failure(&launch.command, &error),
    };

    let (events, received) = mpsc::channel();
    let relayed = child.stdin.take();
    if let Some(server) = relayed {
        std::thread::spawn(move || relay(server, &events));
    }

    let pid = i64::from(child.id());
    let mut supervisor = Supervisor {
        child,
        pid,
        own: i64::from(std::process::id()),
        gone: false,
        code: None,
        cgroup,
        needle: format!("{MARK_VARIABLE}={mark}"),
        known: Known::default(),
    };

    // Who the server's descendants are, looked at while it runs, where its cgroup cannot say:
    // an `npx` leaves its real server to pid 1 the moment it goes, and from then on only having
    // seen it says whose it is (EO-494).
    let tree_watch = supervisor.cgroup.is_none();
    let began = Instant::now();
    let mut next_poll = began + Duration::from_millis(POLL_MS);
    let mut next_tree = began + Duration::from_millis(TREE_POLL_MS);
    let mut relaying = true;
    loop {
        if relaying {
            match received.recv_timeout(Duration::from_millis(EXIT_POLL_MS)) {
                // EOF on stdin: the backend went, however it went.
                Ok(Input::Ended(kept)) => {
                    let _kept = kept;
                    supervisor.end(0);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => relaying = false,
            }
        } else {
            std::thread::sleep(Duration::from_millis(EXIT_POLL_MS));
        }
        // The ordinary ending: the server stopped on its own, so this stops too, reporting what
        // it reported — once whatever it left behind has been ended with it.
        if supervisor.exited() {
            let code = supervisor.code.unwrap_or(0);
            supervisor.end(code);
        }
        let now = Instant::now();
        // The fallback, for a stdin that will never say anything: a pid that has gone is
        // honest evidence.
        if now >= next_poll {
            next_poll += Duration::from_millis(POLL_MS);
            if !alive(started_by) {
                supervisor.end(0);
            }
        }
        if tree_watch && now >= next_tree {
            next_tree += Duration::from_millis(TREE_POLL_MS);
            supervisor.descendants(false);
        }
    }
}
