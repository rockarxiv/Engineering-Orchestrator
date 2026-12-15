//! Windows: the server is started, held and ended by a process outside every job — the holder —
//! from a table read through CIM, with `taskkill /T` waited for before anything else is done
//! (EO-502). The Windows half of `superviseStdioServer.mjs`.
//!
//! Why the holder exists: a backend that is Node starts this supervisor in a job object that is
//! closed, and every process in it ended, when the backend goes, so this process may not get to
//! look at anything. The holder is started detached, so it is in no job, and it starts the
//! server: this process's death reaches nothing of the server's tree, which stays whole until
//! the holder has ended it.
//!
//! The file's holder is Node running the holder's source; this one is this binary, run again
//! with the channel to it named in `HOLDER_VARIABLE`. The channel is an anonymous pipe where the
//! file's is Node's IPC: `end` written down it asks the holder to end the tree, and its closing —
//! this process gone without a word — does the same.

use crate::wintree::{self, Known, Server};
use crate::{EXIT_POLL_MS, MARK_VARIABLE, POLL_MS, js, new_mark, relay, write_stderr};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Names the holder's end of the channel, as a handle value; set only on the holder.
const HOLDER_VARIABLE: &str = "EO_SUPERVISOR_HOLDER_CHANNEL";

/// Windows' own PowerShell, below System32.
const WINDOWS_POWERSHELL: &str = "WindowsPowerShell\\v1.0\\powershell.exe";

/// How long one look at Windows' table, or one taskkill, is given.
const WINDOWS_LOOK_TIMEOUT_MS: u64 = 10000;

/// How long `end` waits for the holder to end the tree — its own budget, and a margin.
const HOLDER_WAIT_MS: u64 = 35000;

/// How long ending the tree may take, looks included, before the holder goes anyway.
const BUDGET_MS: u64 = 30000;

/// Between the holder's looks while the tree is being ended.
const HOLDER_SWEEP_MS: u64 = 100;

/// Every process with its parent and creation time, as `pid ppid FILETIME` lines, with module
/// autoloading off and `Get-CimInstance`'s module imported by its path (EO-645).
const WINDOWS_TABLE_COMMAND: &str = "$PSModuleAutoLoadingPreference = 'None'; Import-Module -Name ($PSHOME + '\\Modules\\CimCmdlets'); Get-CimInstance -Query 'SELECT ProcessId, ParentProcessId, CreationDate FROM Win32_Process' | ForEach-Object { '{0} {1} {2}' -f $_.ProcessId, $_.ParentProcessId, $(if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { 0 }) }";

/// `detached: true`, as libuv spells it.
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
/// `windowsHide`, where Node's `SW_HIDE` is not to be had from std: no console window at all.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The Win32 calls std does not offer: a handle made inheritable, a pid looked at or ended that
/// std did not spawn, and this process's parent.
mod sys {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const HANDLE_FLAG_INHERIT: u32 = 0x1;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;

    #[repr(C)]
    struct ProcessBasicInformation {
        exit_status: i32,
        peb_base_address: *mut c_void,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    // SAFETY: the kernel32 and ntdll functions below, declared as the Windows SDK declares them.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn TerminateProcess(handle: Handle, code: u32) -> i32;
        fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        safe fn GetCurrentProcess() -> Handle;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            handle: Handle,
            class: u32,
            information: *mut c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
    }

    /// Whether `handle` is handed on to the processes this one starts.
    pub fn set_inheritable(handle: std::os::windows::io::RawHandle, inheritable: bool) {
        let flags = if inheritable { HANDLE_FLAG_INHERIT } else { 0 };
        // SAFETY: `handle` is an open pipe handle this process owns; only its flags change.
        unsafe {
            SetHandleInformation(handle.cast(), HANDLE_FLAG_INHERIT, flags);
        }
    }

    /// `process.ppid` as libuv reads it: the process this one was started by, or -1.
    pub fn parent_pid() -> i64 {
        let mut information = ProcessBasicInformation {
            exit_status: 0,
            peb_base_address: std::ptr::null_mut(),
            affinity_mask: 0,
            base_priority: 0,
            unique_process_id: 0,
            inherited_from_unique_process_id: 0,
        };
        let length = u32::try_from(std::mem::size_of::<ProcessBasicInformation>()).unwrap_or(0);
        // SAFETY: class 0 (ProcessBasicInformation) writes exactly one such struct into
        // `information`, which is that size and lives for the call.
        let status = unsafe {
            NtQueryInformationProcess(
                GetCurrentProcess(),
                0,
                (&raw mut information).cast(),
                length,
                std::ptr::null_mut(),
            )
        };
        if status >= 0 {
            i64::try_from(information.inherited_from_unique_process_id).unwrap_or(-1)
        } else {
            -1
        }
    }

    /// Opens `pid` as libuv's `uv_kill` does, runs `act` on it, and closes it; the error the
    /// open failed with otherwise.
    fn with_process<T>(pid: i64, act: impl FnOnce(Handle) -> T) -> Result<T, i32> {
        let Ok(pid) = u32::try_from(pid) else {
            return Err(87);
        };
        // SAFETY: plain values in; the handle answered is closed below and nowhere else.
        let handle = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
        let answer = act(handle);
        // SAFETY: `handle` was opened above and is closed once.
        unsafe {
            CloseHandle(handle);
        }
        Ok(answer)
    }

    /// `process.kill(pid, 0)` not throwing, or throwing `EPERM`: the process is there.
    pub fn alive(pid: i64) -> bool {
        match with_process(pid, |handle| {
            let mut status = 0u32;
            // SAFETY: `handle` is open for the call, and `status` is a u32 it writes.
            if unsafe { GetExitCodeProcess(handle, &raw mut status) } == 0 {
                return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
            }
            status == STILL_ACTIVE
        }) {
            Ok(alive) => alive,
            Err(code) => code == ERROR_ACCESS_DENIED,
        }
    }

    /// `process.kill(pid, "SIGKILL")`: TerminateProcess, errors ignored as the file ignores them.
    pub fn terminate(pid: i64) {
        let _ = with_process(pid, |handle| {
            // SAFETY: `handle` is open for the call, with PROCESS_TERMINATE.
            unsafe { TerminateProcess(handle, 1) }
        });
    }
}

pub use sys::parent_pid;

/// `Date.now()`.
fn now_ms() -> i128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i128::try_from(elapsed.as_millis()).unwrap_or(0))
        .unwrap_or(0)
}

/// One of Windows' own programs, by its System32 path: the backend chose this process's PATH,
/// and finding or ending the server's tree must not depend on what it put there.
fn system_executable(relative: &str) -> String {
    let configured = std::env::var("SystemRoot")
        .or_else(|_| std::env::var("SYSTEMROOT"))
        .unwrap_or_default();
    let bytes = configured.as_bytes();
    let absolute = matches!(bytes.first(), Some(b'\\' | b'/'))
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/'));
    let root = if absolute {
        configured.as_str()
    } else {
        "C:\\Windows"
    };
    format!(
        "{}\\System32\\{relative}",
        root.trim_end_matches(['\\', '/']).replace('/', "\\")
    )
}

/// `execFile(file, argv, { timeout })`: its output where it exits 0 within the time, none where
/// it fails, cannot start, or does not answer in time — then it is ended.
fn run(file: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(file)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let mut stderr = child.stderr.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
    let deadline = Instant::now() + Duration::from_millis(WINDOWS_LOOK_TIMEOUT_MS);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader.join().ok()?;
    status
        .filter(std::process::ExitStatus::success)
        .map(|_| String::from_utf8_lossy(&bytes).into_owned())
}

/// The holder's server, and what it knows of its tree.
struct Holder {
    server: Mutex<Child>,
    /// The server's exit code, once it has exited.
    exit: Mutex<Option<i32>>,
    known: Mutex<Known>,
    window: Server,
    own: i64,
    ending: AtomicBool,
    powershell: String,
    taskkill: String,
}

impl Holder {
    fn server_exited(&self) -> bool {
        let Ok(mut exit) = self.exit.lock() else {
            return true;
        };
        if exit.is_none()
            && let Ok(mut server) = self.server.lock()
        {
            match server.try_wait() {
                Ok(Some(status)) => *exit = Some(status.code().unwrap_or(0)),
                Ok(None) => {}
                Err(_) => *exit = Some(0),
            }
        }
        exit.is_some()
    }

    /// The tree as the table says it is now; none where the table cannot be read.
    fn look(&self) -> Option<Vec<i64>> {
        let listing = run(
            &self.powershell,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                WINDOWS_TABLE_COMMAND,
            ],
        )?;
        let mut known = self.known.lock().ok()?;
        Some(wintree::look(&listing, self.window, self.own, &mut known))
    }

    /// Ends the tree in the order that works on Windows — a look while the server still
    /// parents what it started, `taskkill /T` waited for, then looks and a kill to what they
    /// find until nothing is left or the budget is spent — and then this process.
    fn end_tree(&self, code: i32) {
        if self.ending.swap(true, Ordering::SeqCst) {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(BUDGET_MS);
        self.look();
        if !self.server_exited() {
            let pid = self.window.pid.to_string();
            run(&self.taskkill, &["/pid", &pid, "/T", "/F"]);
        }
        loop {
            let left = self.look();
            for &pid in left.iter().flatten() {
                sys::terminate(pid);
            }
            if left.as_ref().is_some_and(Vec::is_empty) || Instant::now() >= deadline {
                break;
            }
            // A table that cannot be read says nothing more on the next look; with the server
            // gone, taskkill has done what can be done.
            if left.is_none() && self.server_exited() {
                break;
            }
            std::thread::sleep(Duration::from_millis(HOLDER_SWEEP_MS));
        }
        std::process::exit(code);
    }
}

/// Runs as the holder when this binary was started as one, and never returns then.
pub fn hold_if_asked() {
    if let Some(channel) = std::env::var_os(HOLDER_VARIABLE) {
        hold(&channel);
    }
}

fn hold(channel: &OsStr) -> ! {
    let handle = channel
        .to_str()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    // SAFETY: the supervisor made this pipe handle inheritable for this process alone and named
    // it here; nothing else in this process holds it, so this is its one owner.
    let channel = (handle != 0).then(|| unsafe { File::from_raw_handle(handle as RawHandle) });
    if let Some(channel) = &channel {
        // Not handed on to the server.
        sys::set_inheritable(channel.as_raw_handle(), false);
    }
    let mut argv = std::env::args_os().skip(1);
    let command = argv.next().unwrap_or_default();
    let args: Vec<OsString> = argv.collect();
    if command.is_empty() {
        js::empty_command();
    }

    let spawned_after = wintree::file_time(now_ms() - 1000);
    let spawned = Command::new(&command)
        .args(&args)
        .env_remove(HOLDER_VARIABLE)
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let spawned_before = wintree::file_time(now_ms() + 1000);
    let mut server = match spawned {
        Ok(server) => server,
        Err(error) => js::spawn_failure(&command, &error),
    };
    let input = server.stdin.take();
    let holder = Arc::new(Holder {
        window: Server {
            pid: i64::from(server.id()),
            spawned_after,
            spawned_before,
        },
        server: Mutex::new(server),
        exit: Mutex::new(None),
        known: Mutex::new(Known::default()),
        own: i64::from(std::process::id()),
        ending: AtomicBool::new(false),
        powershell: system_executable(WINDOWS_POWERSHELL),
        taskkill: system_executable("taskkill.exe"),
    });

    // EOF is passed on only once a look has seen the tree: a server that exits on it takes its
    // undetached children with it, and what those detached is then known only by having been
    // seen. A write the server refuses stops the relay, as Node's pipe pauses on it.
    if let Some(input) = input {
        let holder = Arc::clone(&holder);
        std::thread::spawn(move || {
            relay::relay(input, |ended| {
                // `end: false`, and the holder's `end` handler: a look, then EOF passed on.
                let (relay::Ended::Eof(kept) | relay::Ended::Failed(kept)) = ended;
                holder.look();
                drop(kept);
            });
        });
    }

    // `end` from the supervisor, or its channel dropping without that: the supervisor was killed.
    {
        let holder = Arc::clone(&holder);
        std::thread::spawn(move || {
            if let Some(mut channel) = channel {
                let mut byte = [0u8; 16];
                let _ = channel.read(&mut byte);
            }
            holder.end_tree(0);
        });
    }

    // The server exiting on its own: what it left is ended, and this exits with its code.
    loop {
        if holder.server_exited() {
            let code = holder.exit.lock().ok().and_then(|exit| *exit).unwrap_or(0);
            holder.end_tree(code);
            // Another thread is ending the tree, and exits when it is done.
            loop {
                std::thread::park();
            }
        }
        std::thread::sleep(Duration::from_millis(EXIT_POLL_MS));
    }
}

/// `process.stdin.pipe(child.stdin)` into the holder, and through it the server: at EOF the
/// holder's stdin is closed (`end: true`) and `end` asked for; on a failure, `end` with it open.
fn relay_to(holder: ChildStdin, events: &mpsc::Sender<Option<ChildStdin>>) {
    relay::relay(holder, |ended| {
        let kept = match ended {
            relay::Ended::Eof(_) => None,
            relay::Ended::Failed(kept) => kept,
        };
        let _ = events.send(kept);
    });
}

/// The holder as this process holds it: the child, its exit once it has one, and the channel.
struct Watched {
    holder: Child,
    exit: Option<i32>,
    channel: std::io::PipeWriter,
}

impl Watched {
    fn exited(&mut self) -> bool {
        if self.exit.is_none() {
            match self.holder.try_wait() {
                Ok(Some(status)) => self.exit = Some(status.code().unwrap_or(0)),
                Ok(None) => {}
                Err(_) => self.exit = Some(0),
            }
        }
        self.exit.is_some()
    }

    /// The holder is told to end the tree, and waited on; then this process exits with `code`.
    fn end(&mut self, code: i32) -> ! {
        if !self.exited() {
            // Gone: the holder has seen the channel drop and is ending the tree.
            let _ = self.channel.write_all(b"end");
        }
        let deadline = Instant::now() + Duration::from_millis(HOLDER_WAIT_MS);
        while !self.exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(EXIT_POLL_MS));
        }
        if !self.exited() {
            write_stderr(&format!(
                "eo: the supervised server's holder did not finish ending its tree: {}\n",
                self.holder.id()
            ));
        }
        std::process::exit(code);
    }
}

/// Runs the holder until the backend goes or the server does, then has the holder end the tree.
pub fn supervise(command: &OsStr, args: &[OsString], started_by: i64) -> ! {
    let mark = new_mark();
    let executable = std::env::current_exe().unwrap_or_default();
    let (reader, channel) = match std::io::pipe() {
        Ok(pair) => pair,
        Err(error) => js::spawn_failure(executable.as_os_str(), &error),
    };
    sys::set_inheritable(reader.as_raw_handle(), true);
    let spawned = Command::new(&executable)
        .arg(command)
        .args(args)
        .env(MARK_VARIABLE, &mark)
        .env(
            HOLDER_VARIABLE,
            (reader.as_raw_handle() as usize).to_string(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn();
    drop(reader);
    let mut holder = match spawned {
        Ok(holder) => holder,
        Err(error) => js::spawn_failure(executable.as_os_str(), &error),
    };
    let delay = js::number(
        &std::env::var("EO_SUPERVISOR_ADOPT_DELAY_MS").unwrap_or_else(|_| "0".to_string()),
    );
    if delay > 0.0 && delay.is_finite() {
        std::thread::sleep(Duration::from_secs_f64(delay / 1000.0));
    }

    let (events, received) = mpsc::channel();
    if let Some(input) = holder.stdin.take() {
        std::thread::spawn(move || relay_to(input, &events));
    }

    let mut watched = Watched {
        holder,
        exit: None,
        channel,
    };
    let mut next_poll = Instant::now() + Duration::from_millis(POLL_MS);
    let mut relaying = true;
    loop {
        if relaying {
            match received.recv_timeout(Duration::from_millis(EXIT_POLL_MS)) {
                Ok(kept) => {
                    let _kept = kept;
                    watched.end(0);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => relaying = false,
            }
        } else {
            std::thread::sleep(Duration::from_millis(EXIT_POLL_MS));
        }
        if watched.exited() {
            let code = watched.exit.unwrap_or(0);
            watched.end(code);
        }
        if Instant::now() >= next_poll {
            next_poll += Duration::from_millis(POLL_MS);
            if !sys::alive(started_by) {
                watched.end(0);
            }
        }
    }
}
